//! Commit closing is a private exchange between the repository's Issues installation and
//! its local projects. No tool can supply a pusher or a repository to this path. The reader
//! leaves its resolved batches in the existing durable inbox until the destination commits.
//! A crash after a remote commit replays the same batch. Issues deduplicates inside its write.

use super::*;
use crate::actors::signing::CONFIG_BRANCH;
use crate::clients::existing_repo_handle;
use tartan_config::issues::ID;
use tartan_identity_api::AccountsNamed;

const WORK: &str = "issueBatches";
const BATCH: usize = 50;

type Target = (String, u32);
type Line = (String, String, u32);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Batch {
    installation: String,
    project: String,
    targets: Vec<Target>,
}

/// Private actor message. Only the host running the reader's inbox constructs one.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CloseIssues {
    repo: String,
    reader: String,
    push: Envelope,
    batch: Batch,
}

impl Action for CloseIssues {
    type Output = Option<String>;
    const NAME: &'static str = "closeLandedIssues";
}

impl Handler<CloseIssues> for Extension {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: CloseIssues,
    ) -> Result<Option<String>> {
        let _call = self.write_calls("issues.close").await;
        self.close_landed(&ctx, &action).await
    }
}

pub(super) fn reader(spec: &InstallationSpec, push: &Envelope) -> bool {
    spec.extension_id == ID && spec.project.is_none() && push.kind == "ref.updated"
}

fn commit(id: &str) -> bool {
    matches!(id.len(), 40 | 64)
        && id.bytes().all(|c| c.is_ascii_hexdigit())
        && !id.bytes().all(|c| c == b'0')
}

pub(super) fn pusher<'a>(repo: &str, push: &'a Envelope) -> Option<&'a str> {
    let data = &push.data;
    let account = data["pusher"].as_str()?;
    (push.source == format!("repo:{repo}")
        && push.kind == "ref.updated"
        && data["action"] == "update"
        && data["ref_name"] == CONFIG_BRANCH
        && data.get("trusted").is_none_or(|v| v == true)
        && data.get("imported").is_none_or(|v| v == false)
        && data["host_seq"].is_u64()
        && commit(data["old"].as_str()?)
        && commit(data["new"].as_str()?)
        && crate::actors::inbox::is_person(account))
    .then_some(account)
}

fn enabled(config: &Value, project: &str) -> bool {
    let settings = &config["closeFromCommits"];
    if project.is_empty() {
        return settings["repository"] == true;
    }
    settings["projects"]
        .as_array()
        .is_some_and(|names| names.iter().any(|name| name == project))
}

fn resolve(
    config: &Value,
    owners: &BTreeMap<String, String>,
    lines: Vec<Line>,
) -> BTreeMap<String, BTreeSet<Target>> {
    let mut groups = BTreeMap::<String, BTreeSet<Target>>::new();
    for (sha, selector, n) in lines {
        let Some(project) = selector
            .strip_prefix('#')
            .or_else(|| owners.get(&selector).map(String::as_str))
        else {
            continue;
        };
        if enabled(config, project) && commit(&sha) && (1..=i32::MAX as u32).contains(&n) {
            groups
                .entry(project.to_owned())
                .or_default()
                .insert((sha, n));
        }
    }
    groups
}

/// Consume the reader's private effect before it can reach the public outbox. Resolve only
/// the prefixes that survived whole-path parsing. No remote path is part of this protocol.
pub(super) async fn bind(
    ctx: &Ctx<Extension>,
    spec: &InstallationSpec,
    effects: &mut Vec<Effect>,
) -> Result<Option<Vec<Batch>>, StageError> {
    let mut lines = Vec::new();
    for effect in std::mem::take(effects) {
        match effect {
            Effect::Emit { kind, data, .. } if kind == "commit.targets" => {
                lines.extend(
                    serde_json::from_str::<Vec<Line>>(&data)
                        .map_err(|error| StageError::Rejected(error.into()))?,
                );
            }
            other => effects.push(other),
        }
    }
    if lines.is_empty() {
        return Ok(None);
    }
    let repo = existing_repo_handle(&ctx.client()?, &spec.repo_id)?;
    let prefixes: BTreeSet<_> = lines
        .iter()
        .filter(|(_, s, _)| tartan_config::issues::valid_prefix(s))
        .map(|(_, s, _)| s.clone())
        .collect();
    let owners = if prefixes.is_empty() {
        BTreeMap::new()
    } else {
        repo.send(crate::IssueOwners {
            prefixes: prefixes.into_iter().collect(),
        })
        .await?
    };
    let config =
        serde_json::from_str(&spec.config).map_err(|error| StageError::Rejected(error.into()))?;
    let mut batches = Vec::new();
    for (project, targets) in resolve(&config, &owners, lines) {
        let Some(info) = repo
            .send(crate::InstallationQuery {
                project: project.clone(),
                extension_id: ID.to_owned(),
            })
            .await?
        else {
            continue;
        };
        for chunk in targets.into_iter().collect::<Vec<_>>().chunks(BATCH) {
            batches.push(Batch {
                installation: info.installation_id.clone(),
                project: project.clone(),
                targets: chunk.to_vec(),
            });
        }
    }
    Ok((!batches.is_empty()).then_some(batches))
}

pub(super) fn pending(push: &Envelope) -> bool {
    push.data.get(WORK).is_some()
}

pub(super) fn save(push: &Envelope, batches: &[Batch]) -> Result<String> {
    let mut next = push.clone();
    next.data[WORK] = serde_json::to_value(batches)?;
    Ok(serde_json::to_string(&next)?)
}

/// As for a manual close, use the live installation's declared access and the applied
/// repository permissions of linked identities, including forge owners. Authorship and
/// the caller's right to land a pull confer no rights on their own.
async fn authorised(
    ctx: &Ctx<Extension>,
    repo: &str,
    account: &str,
    manifest: &Manifest,
) -> Result<bool> {
    let client = ctx.client()?;
    let access = existing_repo_handle(&client, repo)?
        .send(crate::RepoStatusQuery {})
        .await?
        .access;
    let mut references: Vec<_> = services()?.owners.iter().map(|o| o.canonical()).collect();
    let contract = ToolContract::resolve(manifest.contributes.tool("close"));
    for person in access.people.into_values() {
        let names: Vec<_> = person.permissions.names().collect();
        if Held::new(&names, manifest).allows(contract.right, &contract.allow) {
            references.push(person.identity);
        }
    }
    let accounts = crate::identity_handle(&client)?
        .send(AccountsNamed { references })
        .await?;
    Ok(accounts.iter().any(|id| id == account))
}

impl Extension {
    /// Under this installation's write lock. Never invoke another installation from this
    /// method. A project can only receive a batch bound to its own still-active identity.
    async fn close_landed(&self, ctx: &Ctx<Self>, request: &CloseIssues) -> Result<Option<String>> {
        let Some(account) = pusher(&request.repo, &request.push) else {
            return Ok(Some("The push has no trusted person.".into()));
        };
        let batch = &request.batch;
        if self.id != batch.installation
            || batch.targets.len() > BATCH
            || !self.apply_plan(ctx, &request.repo).await?
        {
            return Ok(Some("The target installation is no longer active.".into()));
        }
        let (spec, loaded) = self.installed(ctx).await?;
        if spec.extension_id != ID
            || spec.repo_id != request.repo
            || spec.project.as_ref().map_or("", |p| p.name.as_str()) != batch.project
            || !loaded
                .package
                .manifest
                .subscribe
                .iter()
                .any(|s| s.event == "ref.updated" && s.repository_only)
        {
            return Ok(Some(
                "The destination does not support commit closing.".into(),
            ));
        }
        let repo = existing_repo_handle(&ctx.client()?, &request.repo)?;
        let reader = repo
            .send(PlanQuery {
                installation_id: request.reader.clone(),
            })
            .await?;
        let active = if let Some(entry) = reader {
            entry.spec.extension_id == ID
                && entry.spec.project.is_none()
                && enabled(&serde_json::from_str(&entry.spec.config)?, &batch.project)
        } else {
            false
        };
        if !active {
            return Ok(Some(
                "Commit closing is no longer enabled for this destination.".into(),
            ));
        }
        if !authorised(ctx, &request.repo, account, &loaded.package.manifest).await? {
            return Ok(Some(format!(
                "{account} does not have permission to close these issues."
            )));
        }
        let mut event = to_extension_event(&request.push, &spec);
        event.actor = Caller::user(account).to_extension();
        event.kind = "issues.close".into();
        event.data = json!({"targets": batch.targets}).to_string();
        self.deliver_closing(ctx, &spec, &loaded, &event).await?;
        Ok(None)
    }

    /// Exactly one component call per batch, with no outbound calls or Git writes.
    async fn deliver_closing(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        event: &tartan_extensions::Event,
    ) -> Result<()> {
        let limits = loaded.package.manifest.limits_for(CallEntry::Event);
        let tx = self.begin_call_tx(ctx, "ext_issue_closing", limits).await?;
        let env = self.environment(spec, loaded, CallEntry::Event, self.tx_sql(ctx, tx.clone()));
        let staged: Result<_> = async {
            let outcome = loaded.component.on_event(env, event).await?;
            if let Err(error) = outcome.result {
                bail!("Issues failed to process a closing batch: {error:?}");
            }
            let prepared =
                self.prepare_effects(spec, &loaded.package.manifest, None, outcome.effects)?;
            self.stage_effects_in_tx(&tx, spec, prepared)
                .await
                .map_err(Into::into)
        }
        .await;
        let staged = match staged {
            Ok(staged) => staged,
            Err(error) => {
                let _ = tx.rollback().await;
                return Err(error);
            }
        };
        tx.commit().await?;
        self.finish_committed_effects(ctx, staged).await
    }

    pub(super) async fn closing_failure(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        push: &Envelope,
        detail: &str,
    ) -> Result<()> {
        let mut event = to_extension_event(push, spec);
        event.kind = "issues.closing-failed".into();
        event.data = json!({"host_seq":push.data["host_seq"],"detail":detail}).to_string();
        self.deliver_closing(ctx, spec, loaded, &event).await
    }

    /// Called under the reader's existing write lock and outside a SQL transaction. Dispatch
    /// local batches directly. Project calls cannot recurse into this reader.
    pub(super) async fn resume_closing(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        push: &Envelope,
        attempts: u32,
    ) -> Result<bool> {
        let mut original = push.clone();
        let mut batches: Vec<Batch> = serde_json::from_value(
            original
                .data
                .as_object_mut()
                .and_then(|o| o.remove(WORK))
                .ok_or_else(|| anyhow!("missing batches"))?,
        )?;
        let batch = batches
            .pop()
            .ok_or_else(|| anyhow!("empty closure batch"))?;
        let request = CloseIssues {
            repo: spec.repo_id.clone(),
            reader: self.id.clone(),
            push: original,
            batch,
        };
        let outcome = if request.batch.installation == self.id {
            self.close_landed(ctx, &request).await
        } else {
            let target = crate::extension_handle(
                &ctx.client()?,
                &request.batch.installation,
                ctx.inner().client_pool_name().map(str::to_owned),
            )?;
            target.send(request.clone()).await
        };
        let reason = match outcome {
            Ok(reason) => reason,
            Err(error) if attempts < 4 => return Err(error),
            Err(error) => {
                tracing::warn!(%error, "gave up on issue closing batch");
                Some("Could not close these issues after five attempts.".into())
            }
        };
        if let Some(reason) = reason {
            let numbers = request
                .batch
                .targets
                .iter()
                .map(|(sha, n)| format!("{}#{n} ({})", request.batch.project, &sha[..8]))
                .collect::<Vec<_>>()
                .join(", ");
            self.closing_failure(ctx, spec, loaded, push, &format!("{reason} {numbers}"))
                .await?;
        }
        let params = super::inbox::done(push)?;
        if batches.is_empty() {
            ctx.sql().execute(super::inbox::DONE, Some(params)).await?;
        } else {
            let mut values = vec![param_text(save(&request.push, &batches)?)];
            values.extend(params);
            ctx.sql()
                .execute(super::inbox::REPLACE, Some(values))
                .await?;
        }
        // Put off this source for the rest of this page so its next event cannot overtake us.
        Ok(batches.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push() -> Envelope {
        Envelope {
            id: "id".into(),
            source: "repo:store".into(),
            seq: 9,
            kind: "ref.updated".into(),
            at_ms: 1,
            traceparent: None,
            tracestate: None,
            data: json!({"action":"update","host_seq":4,"ref_name":"refs/heads/main","old":"a".repeat(40),"new":"b".repeat(40),"pusher":"acct_alice"}),
        }
    }

    #[test]
    fn only_a_trusted_person_updating_the_local_default_branch() {
        let update = push();
        assert_eq!(pusher("store", &update), Some("acct_alice"));
        assert_eq!(pusher("wiki", &update), None);
        for (key, value) in [
            ("pusher", json!("ci:build-1")),
            ("pusher", json!("anon")),
            ("pusher", json!(null)),
            ("old", json!("0".repeat(40))),
            ("new", json!("0".repeat(40))),
            ("action", json!("create")),
            ("action", json!("delete")),
            ("ref_name", json!("refs/heads/topic")),
            ("trusted", json!(false)),
            ("imported", json!(true)),
        ] {
            let mut event = push();
            event.data[key] = value;
            assert_eq!(pusher("store", &event), None, "{event:?}");
        }
    }

    #[test]
    fn spellings_converge_and_projects_never_cross_repositories() {
        let config = json!({"closeFromCommits":{"repository":true,"projects":["site"]}});
        let sha = "a".repeat(40);
        let refs =
            ["#", "#site", "WEB", "SITE", "UNKNOWN", "#other"].map(|s| (sha.clone(), s.into(), 1));
        let owners = BTreeMap::from([
            ("WEB".into(), "site".into()),
            ("SITE".into(), "site".into()),
        ]);
        let groups = resolve(&config, &owners, refs.to_vec());
        assert_eq!(groups.len(), 2);
        assert_eq!(groups["site"], BTreeSet::from([(sha.clone(), 1)]));
        assert_eq!(groups[""], groups["site"]);
        let other = BTreeMap::from([("WEB".into(), "docs".into())]);
        assert!(resolve(&config, &other, vec![(sha.clone(), "WEB".into(), 1)]).is_empty());
        assert!(resolve(&json!({}), &owners, refs.to_vec()).is_empty());
        let pending = Batch {
            installation: "original".into(),
            project: "site".into(),
            targets: groups["site"].iter().cloned().collect(),
        };
        let saved = save(&push(), &[pending]).expect("stored");
        let resumed: Envelope = serde_json::from_str(&saved).expect("inbox round trip");
        let queued: Vec<Batch> =
            serde_json::from_value(resumed.data[WORK].clone()).expect("batches");
        assert_eq!(queued[0].installation, "original");
        assert_eq!(queued[0].targets, [(sha, 1)]);
        assert!(!enabled(
            &json!({"closeFromCommits":{"projects":["docs"]}}),
            &queued[0].project
        ));
    }
}
