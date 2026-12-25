//! An installed extension receives its repository's events through `on-event`, and the events
//! of the other extensions installed on that repository, but nothing from other repositories;
//! what it emits reaches the forge's subscribers. A package's `requires` must be installed by
//! the same configuration. Installations come from pushed `tartan.cue`, and the packages from
//! modules of the fixture, synced into the forge.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_FIXTURE_PACKAGE` (the module directory of
//! `extensions/fixture`), `TARTAN_MODULE_SOURCE` and `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::time::Duration;

use common::{Forge, package, ref_event, repository_module};
use serde_json::{Value, json};
use tartan_extensions::ExtensionPackage;

const FIXTURE: &str = "tartan.fixture";
const LISTENER: &str = "tartan.listener";

fn install(ids: &[&str]) -> String {
    let entries: String = ids
        .iter()
        .map(|id| format!("extensions: \"{id}\": version: \"0.1.0\"\n"))
        .collect();
    format!("package tartan\n{entries}")
}

/// The `seen` tool of `extension` on `acme/<repo>`.
fn seen_tool(repo: &str, extension: &str) -> String {
    format!("/-/api/tree/acme/{repo}/-/extensions/{extension}/tools/seen")
}

/// What `seen` returned: its rows.
fn rows(value: &Value) -> Vec<Value> {
    value["seen"].as_array().cloned().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs TARTAN_FIXTURE_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn an_extension_receives_its_scope_and_emits_its_own() {
    let fixture = package("TARTAN_FIXTURE_PACKAGE");
    let forge = Forge::start("subscriptions-test").await;

    let (status, _) = forge
        .put("/-/api/subscribers/emitted", json!({"pattern": "x.>"}))
        .await;
    assert_eq!(status, 204);
    let (status, _) = forge
        .put("/-/api/subscribers/config", json!({"pattern": "config.*"}))
        .await;
    assert_eq!(status, 204);
    forge
        .ok("/-/api/tree", json!({"kind": "group", "slug": "acme"}))
        .await;
    for repo in ["api", "other"] {
        forge
            .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": repo}))
            .await;
    }
    // The listener is the fixture under another id: it subscribes to what the fixture emits and
    // requires the fixture beside it.
    let mut listener = fixture.manifest.raw.clone();
    listener["id"] = json!(LISTENER);
    listener["subscribe"] = json!([{"event": "x.tartan.fixture.seen", "history": true}]);
    listener["requires"] = json!([FIXTURE]);
    forge.modules.publish(&fixture, &listener, None).await;
    let report = forge.publish(&fixture, &fixture.manifest.raw).await;
    let mut registered = report.registered.clone();
    registered.sort();
    assert_eq!(
        registered,
        vec!["tartan.fixture@0.1.0", "tartan.listener@0.1.0"],
        "{report:?}"
    );

    // The fixture registers with this push, so the ref update of the push itself is not for it.
    forge
        .push_config("acme/api", Some(&install(&[FIXTURE])))
        .await;
    forge
        .until_installed("acme/api", &["tartan.fixture@0.1.0"])
        .await;

    // First fail before staging and again while persisting the retry. On the
    // next delivery, fail after the outbox append and stop the actor once its
    // retry is durable. Both guest writes and the first append must roll back.
    let (_, installations) = forge.get("/-/api/tree/acme/api/-/extensions").await;
    let id = installations[0]["installation_id"]
        .as_str()
        .expect("fixture id");
    tartan_forge::faults::arm_sequence(
        id,
        &[
            "stage_branch_updates",
            "save_inbox_retry",
            "staged_event",
            "inbox_retry_saved",
        ],
    );

    let zero = "0".repeat(40);
    let (a, b) = ("a".repeat(40), "b".repeat(40));
    let batch = json!([
        ref_event(
            "acme/api",
            forge.next_seq(),
            "refs/heads/feature",
            &zero,
            &a
        ),
        ref_event("acme/api", forge.next_seq(), "refs/heads/fail", &zero, &a),
        ref_event("acme/api", forge.next_seq(), "refs/heads/feature", &a, &b),
    ]);
    assert_eq!(forge.hook(&batch).await, 204);
    assert_eq!(
        forge.hook(&batch).await,
        204,
        "a repeated delivery is accepted"
    );
    // Another repository's events never reach the repository's installation.
    let elsewhere = json!([ref_event(
        "acme/other",
        forge.next_seq(),
        "refs/heads/x",
        &zero,
        &a
    )]);
    assert_eq!(forge.hook(&elsewhere).await, 204);

    // The two ref updates it could handle, once each; the failing one became a dead letter
    // without blocking the update after it.
    let seen_tool = seen_tool("api", FIXTURE);
    let seen_tool = seen_tool.as_str();
    let seen = forge
        .until(
            "the fixture's seen tool",
            async || forge.post(seen_tool, json!({})).await.1,
            |value| value["seen"].as_array().is_some_and(|seen| seen.len() >= 2),
        )
        .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        forge.post(seen_tool, json!({})).await.1,
        seen,
        "nothing more arrived"
    );
    let seen = seen["seen"].as_array().expect("a list");
    assert!(
        tartan_forge::faults::armed().is_empty(),
        "injection sequence completed"
    );
    assert_eq!(seen.len(), 2, "{seen:#?}");
    assert!(
        seen[0]["seq"].as_u64().expect("first sequence")
            < seen[1]["seq"].as_u64().expect("second sequence")
    );
    let repo_source = seen[0]["source"].as_str().expect("a source").to_owned();
    assert!(repo_source.starts_with("repo:"), "{repo_source}");
    assert!(
        seen.iter()
            .all(|s| s["type"] == "ref.updated" && s["source"] == repo_source.as_str())
    );

    // What it emitted reached the forge's subscriber.
    let emitted = forge
        .until(
            "the emitted events",
            async || Value::from(forge.received("emitted").await),
            |value| value.as_array().is_some_and(|events| events.len() >= 2),
        )
        .await;
    let emitted = emitted.as_array().expect("a list");
    assert_eq!(emitted.len(), 2, "{emitted:#?}");
    for event in emitted {
        assert_eq!(event["type"], "x.tartan.fixture.seen");
        assert_eq!(event["data"]["data"]["type"], "ref.updated");
    }

    another_extension_on_the_repository_receives_its_events(&forge).await;

    a_project_only_reads_from_the_repositorys_extensions(&forge, &fixture).await;

    timers_follow_committed_calls(&forge).await;
    forge.stop().await;
}

/// Exercise real Rivet deliveries with one missing acknowledgement for each
/// schedule. A is superseded while its event is untracked. B is delivered
/// twice because the adapter retries after losing the first acknowledgement.
async fn timers_follow_committed_calls(forge: &Forge) {
    let (_, installations) = forge.get("/-/api/tree/acme/other/-/extensions").await;
    let id = installations[0]["installation_id"]
        .as_str()
        .expect("fixture id");
    let arm = format!("/-/api/tree/acme/other/-/extensions/{FIXTURE}/tools/arm");
    let seen = seen_tool("other", FIXTURE);
    let fired = |value: &Value, key: &str| {
        rows(value)
            .iter()
            .filter(|row| row["source"] == "timer" && row["type"] == key)
            .count()
    };
    let wait_for_schedule = async || {
        forge
            .until(
                "scheduler reached",
                async || json!(tartan_forge::faults::armed()),
                |armed| armed.as_array().is_some_and(Vec::is_empty),
            )
            .await;
    };
    tartan_forge::faults::arm_sequence(id, &["timer_schedule", "timer_scheduled"]);
    forge.ok(&arm, json!({"delay": 4000})).await;
    wait_for_schedule().await;
    tartan_forge::faults::arm(id, "timer_scheduled");
    let start = std::time::Instant::now();
    forge.ok(&arm, json!({"delay": 6500})).await;
    wait_for_schedule().await;
    let got = forge
        .until(
            "replacement fires",
            async || forge.post(&seen, json!({})).await.1,
            |value| fired(value, "rollup") > 0,
        )
        .await;
    assert!(
        start.elapsed() >= Duration::from_secs(6),
        "stale A consumed B: {got}"
    );
    assert_eq!(
        rows(&got)
            .iter()
            .filter(|row| row["source"] == "tool")
            .count(),
        2
    );
    forge
        .until(
            "both accepted calls reached the outbox",
            async || Value::from(forge.received("emitted").await),
            |v| {
                v.as_array().is_some_and(|events| {
                    events
                        .iter()
                        .filter(|e| e["data"]["data"]["type"] == "armed")
                        .count()
                        == 2
                })
            },
        )
        .await;

    // The inbox has committed its guest write and cursor, but no worker
    // has yet scheduled the timer. On restart only the timer is pending.
    let before = rows(&got)
        .iter()
        .filter(|row| row["type"] == "ref.updated")
        .count();
    tartan_forge::faults::arm(id, "committed");
    forge
        .push_ref(
            "acme/other",
            "refs/heads/timer",
            &"0".repeat(40),
            &"a9".repeat(20),
        )
        .await;
    wait_for_schedule().await;
    forge
        .until(
            "timer recovered after inbox commit",
            async || forge.post(&seen, json!({})).await.1,
            |value| fired(value, "inbox") > 0,
        )
        .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let got = forge.ok(&seen, json!({})).await;
    assert_eq!(fired(&got, "inbox"), 1, "{got}");
    assert_eq!(fired(&got, "rollup"), 1, "{got}");
    assert_eq!(
        rows(&got)
            .iter()
            .filter(|row| row["type"] == "ref.updated")
            .count(),
        before + 1
    );
}

/// The listener's `call` tool on `acme/api` (the fixture's, under another id, with the
/// fixture's `permissions.calls`) calls the fixture's `seen` on the repository `repo`.
async fn call_seen(forge: &Forge, repo: &str) -> (u16, Value) {
    forge
        .post(
            &format!("/-/api/tree/acme/api/-/extensions/{LISTENER}/tools/call"),
            json!({"extension": FIXTURE, "repo": repo, "tool": "seen", "args": {}}),
        )
        .await
}

/// With the fixture and the listener on `acme/api` and the fixture on `acme/other`.
async fn calls_stay_in_the_callers_repository(forge: &Forge) {
    let id = |repo: &'static str| async move {
        let (status, info) = forge.get(&format!("/-/api/tree/acme/{repo}")).await;
        assert_eq!(status, 200, "{info}");
        info["id"].as_str().expect("an id").to_owned()
    };
    let (api, other) = (id("api").await, id("other").await);
    let (status, own) = call_seen(forge, &api).await;
    assert_eq!(status, 200, "{own}");
    assert!(own["result"]["seen"].is_array(), "{own}");
    a_single_tool_grant_is_not_delegated(forge, &api).await;
    // The fixture is installed on acme/other too, but an installation never calls into another
    // repository.
    let (status, denied) = call_seen(forge, &other).await;
    assert_eq!(status, 403, "{denied}");
    assert!(
        denied.to_string().contains("its own repository"),
        "{denied}"
    );
}

/// A grant for the listener's participate tool reaches the listener, but when
/// that calls the second installation the host supplies only the token's read right.
async fn a_single_tool_grant_is_not_delegated(forge: &Forge, repo: &str) {
    let session = common::cli_session(forge, &forge.identity.owner).await;
    let (_, tools) = forge.get("/-/api/tree/acme/api/-/tools").await;
    let call = tools
        .as_array()
        .expect("tools")
        .iter()
        .find(|t| t["extension"] == LISTENER && t["name"] == "call")
        .expect("listener");
    assert_eq!(call["access"], "participate");
    let token: Value = forge
        .http
        .post(format!("{}/-/api/tokens", forge.base))
        .bearer_auth(session)
        .json(
            &json!({"name":"listen","repos":["acme/api"],"scopes":["read"],"expires_in_days":1,
            "tool_grant":{"extension":LISTENER,"tool":"call","pin":call["pin"]}}),
        )
        .send()
        .await
        .expect("mint")
        .error_for_status()
        .expect("grant")
        .json()
        .await
        .expect("token");
    let response = forge
        .http
        .post(format!(
            "{}/-/api/tree/acme/api/-/extensions/{LISTENER}/tools/call",
            forge.base
        ))
        .bearer_auth(token["secret"].as_str().expect("secret"))
        .json(&json!({"extension":FIXTURE,"repo":repo,"tool":"seen","args":{}}))
        .send()
        .await
        .expect("nested call");
    let status = response.status();
    let refusal = response.text().await.expect("refusal");
    assert_eq!(status.as_u16(), 403, "{refusal}");
    assert!(
        refusal.contains("read-only") && refusal.contains("tartan.fixture seen"),
        "{refusal}"
    );
}

/// A participant may call the listener's `call` (declared `participate`), but the call it makes
/// for them runs at their level: the fixture's `seen` is declared `write`, so the nested call is
/// refused with `denied` (spec forge-access, design D4).
async fn a_participants_call_stays_within_participate(forge: &Forge) {
    use tartan_config::deployment::Readers;
    let carol_did = forge
        .identity
        .devnet
        .did("carol.test")
        .await
        .expect("carol");
    let joining = forge
        .gateway_participating(
            Readers::Owners,
            Readers::Listed(vec![carol_did.parse().expect("a DID")]),
        )
        .await;
    let carol = common::sign_in(&joining, "carol.test", "/", None)
        .await
        .session();
    let (status, info) = forge.get("/-/api/tree/acme/api").await;
    assert_eq!(status, 200, "{info}");
    let api = info["id"].as_str().expect("an id").to_owned();
    let response = common::browser()
        .post(format!(
            "{joining}/-/api/tree/acme/api/-/extensions/{LISTENER}/tools/call"
        ))
        .header("cookie", format!("tartan_session={carol}"))
        .header("origin", &joining)
        .json(&json!({"extension": FIXTURE, "repo": api, "tool": "seen", "args": {}}))
        .send()
        .await
        .expect("answers");
    let status = response.status().as_u16();
    let refusal: Value = response.json().await.unwrap_or_default();
    assert_eq!(status, 403, "{refusal}");
    assert!(
        refusal
            .to_string()
            .contains("participants may call only participate tools"),
        "{refusal}"
    );
    // Her own call of `seen` is refused the same way, before it reaches the fixture.
    let response = common::browser()
        .post(format!("{joining}{}", seen_tool("api", FIXTURE)))
        .header("cookie", format!("tartan_session={carol}"))
        .header("origin", &joining)
        .json(&json!({}))
        .send()
        .await
        .expect("answers");
    assert_eq!(response.status().as_u16(), 403);
}

async fn another_extension_on_the_repository_receives_its_events(forge: &Forge) {
    // The fixture on another repository emits events of its own.
    forge
        .push_config("acme/other", Some(&install(&[FIXTURE])))
        .await;
    forge
        .until_installed("acme/other", &["tartan.fixture@0.1.0"])
        .await;
    let zero = "0".repeat(40);
    forge
        .push_ref("acme/other", "refs/heads/y", &zero, &"c".repeat(40))
        .await;
    let other_seen = seen_tool("other", FIXTURE);
    forge
        .until(
            "the other repository's fixture",
            async || forge.post(&other_seen, json!({})).await.1,
            |value| !rows(value).is_empty(),
        )
        .await;

    // Without the fixture it requires, the listener is refused and nothing changes. The
    // refusal is looked up by its problem: actors an earlier test process left on the same
    // engine can be woken by this one and report to its subscribers too.
    forge
        .push_config("acme/api", Some(&install(&[LISTENER])))
        .await;
    forge
        .until(
            "the refused configuration",
            async || Value::from(forge.received("config").await),
            |events| {
                events.as_array().is_some_and(|e| {
                    e.iter().any(|e| {
                        e["type"] == "config.refused"
                            && e["data"]["problems"]
                                .to_string()
                                .contains("tartan.listener requires tartan.fixture")
                    })
                })
            },
        )
        .await;
    assert_eq!(
        forge.installed("acme/api").await,
        vec!["tartan.fixture@0.1.0"]
    );

    // Installed beside the fixture, the listener receives everything the fixture on its own
    // repository emitted, from before it was installed too, and nothing from the other one.
    forge
        .push_config("acme/api", Some(&install(&[FIXTURE, LISTENER])))
        .await;
    forge
        .until_installed(
            "acme/api",
            &["tartan.fixture@0.1.0", "tartan.listener@0.1.0"],
        )
        .await;
    let (_, installations) = forge.get("/-/api/tree/acme/api/-/extensions").await;
    let fixture_source = installations
        .as_array()
        .and_then(|list| list.iter().find(|i| i["extension_id"] == FIXTURE))
        .and_then(|i| i["installation_id"].as_str())
        .map(|id| format!("extension:{id}"))
        .expect("the fixture's installation");
    let fixture_seen = seen_tool("api", FIXTURE);
    let listener_seen = seen_tool("api", LISTENER);
    let heard = forge
        .until(
            "the listener hears every event the fixture emitted",
            async || {
                let emitted = rows(&forge.post(&fixture_seen, json!({})).await.1).len();
                let heard = forge.post(&listener_seen, json!({})).await.1;
                json!({ "emitted": emitted, "heard": heard })
            },
            |value| {
                let heard = rows(&value["heard"]).len();
                heard > 0 && Some(heard as u64) == value["emitted"].as_u64()
            },
        )
        .await;
    calls_stay_in_the_callers_repository(forge).await;
    a_participants_call_stays_within_participate(forge).await;

    let heard = rows(&heard["heard"]);
    assert!(
        heard
            .iter()
            .all(|row| row["type"] == "x.tartan.fixture.seen"
                && row["source"] == fixture_source.as_str()),
        "{heard:#?}"
    );
}

/// A project without an extension reads from the repository's installation of it, through its
/// `read` tools only.
async fn a_project_only_reads_from_the_repositorys_extensions(
    forge: &Forge,
    fixture: &ExtensionPackage,
) {
    const SHARED: &str = "tartan.shared";
    const CALLER: &str = "tartan.caller";
    forge
        .ok("/-/api/tree/acme", json!({"kind": "repo", "slug": "mono"}))
        .await;
    let mut shared = fixture.manifest.raw.clone();
    shared["id"] = json!(SHARED);
    for tool in shared["contributes"]["tools"]
        .as_array_mut()
        .expect("tools")
    {
        if tool["name"] == "seen" {
            tool["access"] = json!("read");
            tool["input"] = json!({
                "type":"object", "additionalProperties":false,
                "properties":{"limit":{"type":"integer","minimum":1,"maximum":2}}
            });
        }
    }
    let mut caller = fixture.manifest.raw.clone();
    caller["id"] = json!(CALLER);
    caller["permissions"]["calls"] = json!({SHARED: ["seen", "call"]});
    forge.modules.publish(fixture, &shared, None).await;
    forge.publish(fixture, &caller).await;
    forge
        .push_files(
            "acme/mono",
            &[
                ("cue.mod/module.cue", &repository_module()),
                ("tartan.cue", &install(&[SHARED])),
                ("api/env.cue", "package cuenv\n\nname: \"api\"\n"),
                ("api/tartan.cue", &install(&[CALLER])),
            ],
        )
        .await;

    let (_, info) = forge.get("/-/api/tree/acme/mono").await;
    let repo = info["id"].as_str().expect("an id");
    let path = format!("/-/api/tree/acme/mono/-/projects/api/extensions/{CALLER}/tools/call");
    let call = |tool: &'static str| {
        forge.post(
            &path,
            json!({"extension": SHARED, "repo": repo, "tool": tool, "args": {}}),
        )
    };
    let reply = forge
        .until(
            "the project's call to be answered",
            async || {
                let (status, body) = call("seen").await;
                json!({"status": status, "body": body})
            },
            |reply| reply["status"] == 200,
        )
        .await;
    assert!(reply["body"]["result"]["seen"].is_array(), "{reply}");

    // The outer tool accepts any object. A read-only nested installation
    // enforces its own schema even though the fixture ignores its arguments.
    for invalid in [json!({"extra":1}), json!({"limit":3})] {
        let (status, refusal) = forge
            .post(
                &path,
                json!({
                    "extension":SHARED, "repo":repo, "tool":"seen", "args":invalid
                }),
            )
            .await;
        assert_eq!(status, 400, "{refusal}");
        assert_eq!(refusal["kind"], "invalid");
    }

    // The owner may use this tool, but not from a project.
    let (status, refusal) = call("call").await;
    assert_eq!(status, 403, "{refusal}");
    assert!(refusal.to_string().contains("may only read"), "{refusal}");
}
