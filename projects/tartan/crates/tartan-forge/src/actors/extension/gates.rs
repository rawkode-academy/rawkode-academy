//! The `gate` export: whether the extension lets refs move, and runs start.

use super::*;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::ci::registry::ReleaseTag;
use crate::ref_gates::{GateRefs, GateReply};
use crate::run_gates::{GateRun, GateSelect, RunGateReply, RunNeed};
use std::collections::BTreeMap;
use tartan_extensions::{GatePoint, Verdict};

impl Handler<GateRefs> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: GateRefs) -> Result<GateReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", GateRefs::NAME, async move {
            self.keep_up(&ctx, action.plan.as_ref()).await?;
            let _call = self.calls.read().await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let point = GatePoint::RefUpdate;
            if !loaded.package.manifest.gates.contains(&point) {
                return Ok(GateReply::Allow);
            }
            let mut context = slot_context(&spec, &action.viewer);
            grant(
                &mut context,
                &Held::new(&action.rights, &loaded.package.manifest),
            );
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Gate, self.read_only_sql(&ctx));
            env.git = self.git(&ctx, &spec, &loaded, None);
            let input = json!({"changes": action.changes, "via": action.via}).to_string();
            let outcome = loaded
                .component
                .gate(env, point.as_str(), &input, &context)
                .await?;
            let missing = outcome.missing_commits;
            let decision = match outcome.result {
                Ok(decision) => decision,
                Err(_) if missing => return Ok(GateReply::NeedsCommits),
                Err(error) => {
                    // The caller only hears of an internal error.
                    tracing::warn!(repo = %spec.repo_id, extension = %spec.extension_id,
                        error = ?error, "a gate failed");
                    bail!("the gate failed: {error:?}")
                }
            };
            Ok(match decision.verdict {
                Verdict::Allow | Verdict::Advise => GateReply::Allow,
                Verdict::Veto if missing => GateReply::NeedsCommits,
                Verdict::Veto => GateReply::Veto(one_line(&decision.message)),
            })
        })
        .await
    }
}

impl Handler<GateRun> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: GateRun) -> Result<RunGateReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", GateRun::NAME, async move {
            self.keep_up(&ctx, Some(&action.plan)).await?;
            let _call = self.calls.read().await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let point = GatePoint::CiStart;
            if !loaded.package.manifest.gates.contains(&point) {
                bail!("the extension no longer decides which runs start");
            }
            // Nobody asks: the forge does, before it starts the run.
            let context = SlotContext {
                viewer: None,
                ..slot_context(&spec, &Caller::user(""))
            };
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Gate, self.read_only_sql(&ctx));
            env.git = self.git(&ctx, &spec, &loaded, None);
            let decision = loaded
                .component
                .gate(
                    env,
                    point.as_str(),
                    &serde_json::to_string(&action.start)?,
                    &context,
                )
                .await?
                .result
                .map_err(|error| anyhow!("the gate failed: {error:?}"))?;
            Ok(match decision.verdict {
                Verdict::Allow => RunGateReply::Allow {
                    hosts: run_hosts(&decision.annotations)?,
                    tags: run_tags(&decision.annotations)?,
                },
                Verdict::Advise => RunGateReply::Hold(one_line(&decision.message)),
                Verdict::Veto => RunGateReply::Refuse(one_line(&decision.message)),
            })
        })
        .await
    }
}

impl Handler<GateSelect> for Extension {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: GateSelect,
    ) -> Result<BTreeMap<String, RunNeed>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", GateSelect::NAME, async move {
            self.keep_up(&ctx, Some(&action.plan)).await?;
            let _call = self.calls.read().await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let point = GatePoint::CiSelect;
            if !loaded.package.manifest.gates.contains(&point) {
                return Ok(BTreeMap::new());
            }
            // Nobody asks: the forge does, before the runs join the queue.
            let context = SlotContext {
                viewer: None,
                ..slot_context(&spec, &Caller::user(""))
            };
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Gate, self.read_only_sql(&ctx));
            env.git = self.git(&ctx, &spec, &loaded, None);
            let decision = loaded
                .component
                .gate(
                    env,
                    point.as_str(),
                    &serde_json::to_string(&action.select)?,
                    &context,
                )
                .await?
                .result
                .map_err(|error| anyhow!("the gate failed: {error:?}"))?;
            if decision.verdict != Verdict::Allow {
                bail!(
                    "the gate can't refuse a run: {}",
                    one_line(&decision.message)
                );
            }
            run_needs(&decision.annotations)
        })
        .await
    }
}

/// What the `annotations` of an answer to `ci.select` say about each run, by its id:
/// `{"runs": {"<run>": {"answer", "message", "evidence"}}}`, or an empty list of annotations.
fn run_needs(annotations: &str) -> Result<BTreeMap<String, RunNeed>> {
    let mut annotations: Value = serde_json::from_str(annotations)?;
    let Some(runs) = annotations.get_mut("runs") else {
        return Ok(BTreeMap::new());
    };
    let mut runs: BTreeMap<String, RunNeed> = serde_json::from_value(runs.take())?;
    for need in runs.values_mut() {
        if need.evidence.to_string().len() > MAX_EVIDENCE_BYTES {
            bail!("the evidence for a run may have at most {MAX_EVIDENCE_BYTES} bytes");
        }
        if !need.message.is_empty() || need.answer.is_some() {
            need.message = one_line(&need.message);
        }
    }
    Ok(runs)
}

/// The most a run keeps of what an extension based its answer on.
const MAX_EVIDENCE_BYTES: usize = 4096;

/// The hosts in the `annotations` of a decision that lets a run start: `{"hosts": [...]}`, or an
/// empty list of annotations.
fn run_hosts(annotations: &str) -> Result<BTreeSet<String>> {
    let annotations: Value = serde_json::from_str(annotations)?;
    let Some(hosts) = annotations.get("hosts") else {
        return Ok(BTreeSet::new());
    };
    let hosts: BTreeSet<String> = serde_json::from_value(hosts.clone())?;
    if hosts.len() > MAX_RUN_HOSTS {
        bail!("a run may reach at most {MAX_RUN_HOSTS} more hosts");
    }
    if let Some(bad) = hosts.iter().find(|host| !is_host_name(host)) {
        bail!("{bad:?} is not a host a run can be let reach");
    }
    Ok(hosts)
}

/// The release tags in the `annotations` of a decision that lets a run start:
/// `{"tags": [{"image": "gitops", "tag": "release"}]}`.
fn run_tags(annotations: &str) -> Result<BTreeSet<ReleaseTag>> {
    let annotations: Value = serde_json::from_str(annotations)?;
    let Some(tags) = annotations.get("tags") else {
        return Ok(BTreeSet::new());
    };
    let tags: BTreeSet<ReleaseTag> = serde_json::from_value(tags.clone())?;
    if tags.len() > MAX_RUN_TAGS {
        bail!("a run may move at most {MAX_RUN_TAGS} release tags");
    }
    if let Some(bad) = tags.iter().find(|tag| !tag.is_valid()) {
        bail!("{:?} can't be a release tag of {:?}", bad.tag, bad.image);
    }
    Ok(tags)
}

/// The most release tags one run may move.
const MAX_RUN_TAGS: usize = 10;

/// The most hosts one run may reach besides those every run may.
const MAX_RUN_HOSTS: usize = 50;

/// Whether `host` is a full domain name in lower case, or `*.` before one. An address never is,
/// so a run can't be let reach the runner's own network.
fn is_host_name(host: &str) -> bool {
    let name = host.strip_prefix("*.").unwrap_or(host);
    let labels: Vec<&str> = name.split('.').collect();
    name.len() <= 253
        && labels.len() > 1
        && labels.iter().all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|label| label.bytes().any(|b| b.is_ascii_lowercase()))
}

/// A Git client shows the reason on one line.
fn one_line(message: &str) -> String {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().filter(|c| !c.is_control()).take(300).collect();
    if line.is_empty() {
        "refused".to_owned()
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_names_runs_and_keeps_its_evidence_short() {
        use crate::run_gates::Need;

        let answer = |evidence: &str| {
            json!({"runs": {"run_1": {
                "answer": "nothing_to_do", "message": "a\nb", "evidence": {"file": evidence},
            }}})
            .to_string()
        };
        let needs = run_needs(&answer("README.md")).expect("an answer");
        assert_eq!(needs["run_1"].answer, Some(Need::NothingToDo));
        assert_eq!(needs["run_1"].message, "a b");
        assert!(run_needs(&answer(&"x".repeat(5000))).is_err());
        assert!(run_needs("[]").expect("none").is_empty());
        assert!(run_needs(r#"{"runs": {"run_1": {"answer": "maybe"}}}"#).is_err());
    }

    #[test]
    fn a_run_moves_the_tags_it_is_given() {
        let tags = run_tags(r#"{"hosts": [], "tags": [{"image": "gitops", "tag": "release"}]}"#)
            .expect("a tag");
        assert_eq!(tags.first().expect("one").image, "gitops");
        assert!(run_tags("[]").expect("none").is_empty());
        for bad in [
            json!({"tags": [{"image": "gitops", "tag": "a".repeat(40)}]}),
            json!({"tags": [{"image": "ci/att_1/gitops", "tag": "release"}]}),
            json!({"tags": [{"image": "gitops"}]}),
        ] {
            assert!(run_tags(&bad.to_string()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_run_may_reach_named_hosts_only() {
        let hosts = run_hosts(r#"{"hosts": ["api.cloudflare.com", "*.r2.example.com"]}"#)
            .expect("two hosts");
        assert_eq!(hosts.len(), 2);
        assert!(run_hosts("[]").expect("none").is_empty());
        for bad in [
            "*",
            "*.com",
            "localhost",
            "169.254.169.254",
            "example.com:22",
            "https://example.com",
            "Example.com",
            "a..com",
            "",
        ] {
            let answer = json!({"hosts": [bad]}).to_string();
            assert!(run_hosts(&answer).is_err(), "{bad:?}");
        }
    }
}
