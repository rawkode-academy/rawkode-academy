//! An org-based forge becomes a tree in place (design D5): each org becomes a top-level group
//! with the same id and slug, its repositories keep their ids and Git host locations, `org/…`
//! placements become `group/…`, and subscribers keep receiving the group's events without a gap
//! or a redelivery. A migration stopped part way completes on the next run, and a webhook for a
//! location the forge does not know yet answers 503 until it does.
//!
//! The org-based forge is seeded with the old schemas through the `legacy-org-seed` test
//! support. Needs a Rivet engine (`RIVET_ENGINE_BINARY_PATH`); see `scripts/e2e.sh`.

mod common;

use std::time::Duration;

use common::{Forge, ref_event};
use serde_json::{Value, json};
use tartan_forge::{
    LegacySeed, Migrate, MigrationPending, ReadEvents, forge_handle, group_handle, repo_handle,
    subscriber_handle,
};

/// The seeded actors' ids. Actor keys outlive a run on a shared engine, so each run seeds new
/// ones, as an org-based forge would have generated.
struct Ids {
    org: String,
    pending_org: String,
    repo: String,
}

impl Ids {
    fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("after 1970")
            .as_nanos();
        Self {
            org: format!("legacy-org-{nanos}"),
            pending_org: format!("legacy-pending-{nanos}"),
            repo: format!("legacy-repo-{nanos}"),
        }
    }
}

fn seed(statements: &[&str]) -> LegacySeed {
    LegacySeed {
        statements: statements.iter().map(|s| (*s).to_owned()).collect(),
    }
}

fn event_row(seq: u64, kind: &str, data: &Value) -> String {
    format!(
        "INSERT INTO _tartan_events (seq, id, type, at_ms, data) VALUES ({seq}, 'legacy-{seq}', '{kind}', 1, '{data}')"
    )
}

/// Seeds what an org-based forge held: the org `acme` with its repository `api` (two events,
/// both delivered to the subscriber `audit`), a pending org `beta`, and a placement `org/acme`.
async fn seed_org_based_forge(forge: &Forge, ids: &Ids) {
    let (org_id, pending_org_id, repo_id) = (
        ids.org.as_str(),
        ids.pending_org.as_str(),
        ids.repo.as_str(),
    );
    let client = &forge.client;
    forge_handle(client)
        .expect("forge")
        .send(seed(&[
            "CREATE TABLE orgs (slug TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE, pool TEXT, ready INTEGER NOT NULL DEFAULT 0)",
            &format!("INSERT INTO orgs (slug, id, pool, ready) VALUES ('acme', '{org_id}', NULL, 1)"),
            &format!("INSERT INTO orgs (slug, id, pool, ready) VALUES ('beta', '{pending_org_id}', NULL, 0)"),
            "INSERT INTO placements (target, pool) VALUES ('org/acme', 'legacy-pool')",
        ]))
        .await
        .expect("seed the forge");

    let org_ready = event_row(1, "org.ready", &json!({"org_id": org_id, "slug": "acme"}));
    let repo_created = event_row(
        2,
        "repo.created",
        &json!({"repo_id": repo_id, "org_id": org_id, "org_slug": "acme", "slug": "api"}),
    );
    group_handle(client, org_id, None)
        .expect("org")
        .send(seed(&[
            "CREATE TABLE org (id TEXT PRIMARY KEY, slug TEXT NOT NULL)",
            "CREATE TABLE repos (slug TEXT PRIMARY KEY, id TEXT NOT NULL UNIQUE, pool TEXT, ready INTEGER NOT NULL DEFAULT 0)",
            &format!("INSERT INTO org (id, slug) VALUES ('{org_id}', 'acme')"),
            &format!("INSERT INTO repos (slug, id, pool, ready) VALUES ('api', '{repo_id}', NULL, 1)"),
            &org_ready,
            &repo_created,
            "INSERT INTO _tartan_deliveries (subscriber, seq) VALUES ('audit', 2)",
        ]))
        .await
        .expect("seed the org");

    repo_handle(client, repo_id, None)
        .expect("repo")
        .send(seed(&[
            "CREATE TABLE repo (id TEXT PRIMARY KEY, org_id TEXT NOT NULL, org_slug TEXT NOT NULL, slug TEXT NOT NULL)",
            &format!("INSERT INTO repo (id, org_id, org_slug, slug) VALUES ('{repo_id}', '{org_id}', 'acme', 'api')"),
        ]))
        .await
        .expect("seed the repository");

    // The subscriber had stored both org events.
    subscriber_handle(client, "audit")
        .expect("subscriber")
        .send(seed(&[&format!(
            "INSERT INTO cursors (source, seq) VALUES ('org:{org_id}', 2)"
        )]))
        .await
        .expect("seed the subscriber");
}

async fn migrate(
    forge: &Forge,
    fail_before_drop: bool,
) -> anyhow::Result<tartan_forge::MigrationReport> {
    forge_handle(&forge.client)?
        .send(Migrate { fail_before_drop })
        .await
}

async fn pending(forge: &Forge) -> bool {
    forge_handle(&forge.client)
        .expect("forge")
        .send(MigrationPending {})
        .await
        .expect("answers")
}

async fn received(forge: &Forge) -> Vec<Value> {
    let (status, events) = forge.get("/-/api/subscribers/audit/events?limit=500").await;
    assert_eq!(status, 200, "{events}");
    events
        .as_array()
        .expect("a list")
        .iter()
        .map(|e| e["event"].clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_org_based_forge_becomes_a_tree() {
    let forge = Forge::start("migration").await;
    let (status, _) = forge
        .put("/-/api/subscribers/audit", json!({"pattern": ">"}))
        .await;
    assert_eq!(status, 204);
    let ids = Ids::new();
    seed_org_based_forge(&forge, &ids).await;
    let (org_id, pending_org_id, repo_id) = (
        ids.org.as_str(),
        ids.pending_org.as_str(),
        ids.repo.as_str(),
    );
    assert!(pending(&forge).await);

    // Stopped between adopting the groups and dropping `orgs`, as a crash would stop it.
    assert!(migrate(&forge, true).await.is_err());
    assert!(pending(&forge).await, "the migration is not complete");
    let unknown = json!([ref_event(
        "elsewhere/unknown",
        1,
        "refs/heads/main",
        &"0".repeat(40),
        &"a".repeat(40)
    )]);
    assert_eq!(
        forge.hook(&unknown).await,
        503,
        "a location the forge does not know yet is retried, not skipped"
    );

    // Run again: it completes, then has nothing more to do.
    let report = migrate(&forge, false).await.expect("migrates");
    assert_eq!((report.groups, report.repos), (2, 1));
    assert!(!pending(&forge).await);
    let again = migrate(&forge, false).await.expect("migrates");
    assert_eq!(
        (again.groups, again.repos),
        (0, 0),
        "a second run migrates nothing"
    );
    assert_eq!(
        forge.hook(&unknown).await,
        204,
        "now an unknown location is skipped"
    );

    // The orgs are top-level groups with the same ids; the repository keeps its id, its Git
    // host location and its clone path.
    let (status, top) = forge.get("/-/api/tree").await;
    assert_eq!(status, 200);
    assert_eq!(
        top,
        json!({"children": [
            {"kind": "group", "slug": "acme", "path": "acme", "open_issues": 0},
            {"kind": "group", "slug": "beta", "path": "beta", "open_issues": 0},
        ], "open_issues": 0})
    );
    let (status, acme) = forge.get("/-/api/tree/acme").await;
    assert_eq!(status, 200, "{acme}");
    assert_eq!(acme["id"], org_id);
    let (status, beta) = forge.get("/-/api/tree/beta").await;
    assert_eq!(status, 200, "{beta}");
    assert_eq!(beta["id"], pending_org_id);
    let (status, repo) = forge.get("/-/api/tree/acme/api").await;
    assert_eq!(status, 200, "{repo}");
    assert_eq!(repo["id"], repo_id);
    assert_eq!(repo["path"], "acme/api");
    assert_eq!(repo["git_location"], "acme/api");
    assert_eq!(repo["clone_url"], format!("{}/acme/api.git", forge.base));

    // `org/acme` is now `group/acme`.
    let (status, pool) = forge.get("/-/api/placements/group/acme").await;
    assert_eq!(status, 200);
    assert_eq!(pool, json!("legacy-pool"));
    let (status, _) = forge.get("/-/api/placements/org/acme").await;
    assert_eq!(status, 400, "org/ targets are gone");

    // The group's log keeps its history under its new source.
    let history = group_handle(&forge.client, org_id, None)
        .expect("group")
        .send(ReadEvents {
            after: 0,
            limit: 100,
        })
        .await
        .expect("reads");
    let kinds: Vec<&str> = history.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["org.ready", "repo.created", "group.ready"]);
    assert!(
        history
            .iter()
            .all(|e| e.source == format!("group:{org_id}"))
    );

    // Pushes reach the repository's log.
    let push = json!([ref_event(
        "acme/api",
        forge.next_seq(),
        "refs/heads/main",
        &"0".repeat(40),
        &"b".repeat(40)
    )]);
    assert_eq!(forge.hook(&push).await, 204);
    let log = repo_handle(&forge.client, repo_id, None)
        .expect("repo")
        .send(ReadEvents {
            after: 0,
            limit: 100,
        })
        .await
        .expect("reads");
    assert!(log.iter().any(|e| e.kind == "push.accepted"), "{log:#?}");

    // The subscriber gets the group's next event, and nothing it had already stored.
    let group_source = format!("group:{org_id}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let events = loop {
        let events = received(&forge).await;
        if events
            .iter()
            .any(|e| e["source"] == group_source.as_str() && e["type"] == "group.ready")
        {
            break events;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no group.ready: {events:#?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let from_group: Vec<&Value> = events
        .iter()
        .filter(|e| e["source"] == group_source.as_str())
        .collect();
    assert_eq!(
        from_group
            .iter()
            .map(|e| e["seq"].as_u64())
            .collect::<Vec<_>>(),
        [Some(3)],
        "no redelivery of the org's events: {from_group:#?}"
    );
    // The pending org was announced by the root, as a retried create would have.
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "group.created" && e["data"]["group_id"] == pending_org_id),
        "{events:#?}"
    );
}
