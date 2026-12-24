//! The `builds` import: listing the repository's pipelines and starting them on the default branch.
//! A start waits in the queue of [`super::branch_updates`].

use super::branch_updates::{GitGrant, principal};
use super::*;
use crate::branch_updates::{BranchOutcome, RefusalCode, RunStartRequest};
use crate::clients::{ci_ledger_handle, existing_repo_handle};
use crate::{ListProjects, ProjectInfo, ProjectQuery, StartCiReply, StartCiRun};
use tartan_config::access::BUILDS_RUN;
use tartan_config::inputs::{self, PipelineInput};
use tartan_extensions::{
    BuildAccess, BuildInput, BuildInputs, BuildPermission, BuildPipeline, BuildStart, Manifest,
};

/// For whom a call may start a pipeline.
pub(super) enum Starter<'a> {
    /// Nobody: it reads, or handles an event.
    Nobody,
    /// The clock, which the pipeline's schedule must allow.
    Timer,
    /// The person behind the call, if their rights allow it.
    Person(&'a GitGrant<'a>),
}

/// The installation repository's pipelines, for one call.
struct RepoBuilds {
    client: rivetkit::client::Client,
    repo_id: String,
    project: Option<String>,
    may_read: bool,
    start_refusal: Option<String>,
}

#[async_trait]
impl BuildAccess for RepoBuilds {
    async fn pipelines(&self) -> Result<Vec<BuildPipeline>> {
        Ok(self
            .projects()
            .await?
            .into_iter()
            .flat_map(pipelines)
            .collect())
    }

    async fn inputs(&self) -> Result<Vec<BuildInputs>> {
        Ok(self
            .projects()
            .await?
            .into_iter()
            .flat_map(declared)
            .collect())
    }

    async fn inputs_refusal(&self, start: &BuildStart) -> Result<Option<String>> {
        let declared = self
            .projects()
            .await?
            .into_iter()
            .find(|project| project.name == start.project)
            .and_then(|mut project| project.ci_inputs.remove(&start.pipeline))
            .unwrap_or_default();
        Ok(inputs::chosen(&declared, start.inputs.iter().cloned().collect()).err())
    }

    fn start_refusal(&self, project: &str) -> Option<String> {
        let reaches = self.project.as_deref().is_none_or(|own| own == project);
        self.start_refusal
            .clone()
            .or_else(|| (!reaches).then(|| "project".to_owned()))
    }
}

impl RepoBuilds {
    /// The projects whose pipelines the installation may see.
    async fn projects(&self) -> Result<Vec<ProjectInfo>> {
        if !self.may_read {
            bail!("the manifest does not declare permissions.builds read");
        }
        let repo = existing_repo_handle(&self.client, &self.repo_id)?;
        Ok(match &self.project {
            Some(name) => {
                let project = ProjectQuery { name: name.clone() };
                repo.send(project).await?.into_iter().collect()
            }
            None => repo.send(ListProjects {}).await?,
        })
    }
}

/// What `project`'s pipelines declare, for those that declare something.
fn declared(project: ProjectInfo) -> Vec<BuildInputs> {
    let input = |input: PipelineInput| BuildInput {
        name: input.name,
        description: input.description,
        kind: input.kind,
        default: input.default,
        required: input.required,
        options: input.options,
    };
    project
        .ci_inputs
        .into_iter()
        .map(|(pipeline, declared)| BuildInputs {
            project: project.name.clone(),
            pipeline,
            problem: inputs::problem(&declared),
            inputs: declared.into_iter().map(input).collect(),
        })
        .collect()
}

fn pipelines(mut project: ProjectInfo) -> Vec<BuildPipeline> {
    let mut names = std::mem::take(&mut project.ci_pipelines);
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| BuildPipeline {
            project: project.name.clone(),
            schedules: project.ci_schedules.remove(&name).unwrap_or_default(),
            manual: project.ci_manual.contains(&name),
            environment: project.ci_environments.remove(&name),
            name,
        })
        .collect()
}

/// Why a call may not start pipelines, if it may not.
fn start_refusal(manifest: &Manifest, starter: &Starter<'_>) -> Option<String> {
    if !manifest
        .permissions
        .builds
        .contains(&BuildPermission::Start)
    {
        return Some("grant".to_owned());
    }
    let may = match starter {
        Starter::Nobody => false,
        Starter::Timer => true,
        Starter::Person(grant) => {
            grant.viewer.kind != CallerKind::Ext
                && grant.held.allows(Right::Write, &[BUILDS_RUN.to_owned()])
        }
    };
    (!may).then(|| "write".to_owned())
}

/// The stored form of the start a call asked for: for the person behind it, or a timer's.
pub(super) fn requested_start(start: BuildStart, viewer: Option<&Caller>) -> RunStartRequest {
    RunStartRequest {
        job: start.job,
        project: start.project,
        pipeline: start.pipeline,
        principal: viewer.map(principal),
        inputs: start.inputs.into_iter().collect(),
    }
}

impl Extension {
    /// The `builds` import of a call, or `None` when the manifest does not declare it.
    pub(super) fn builds(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        loaded: &Loaded,
        starter: Starter<'_>,
    ) -> Option<Arc<dyn BuildAccess>> {
        let manifest = &loaded.package.manifest;
        if manifest.permissions.builds.is_empty() {
            return None;
        }
        Some(Arc::new(RepoBuilds {
            client: ctx.client().ok()?,
            repo_id: spec.repo_id.clone(),
            project: spec.project.as_ref().map(|project| project.name.clone()),
            may_read: manifest.permissions.builds.contains(&BuildPermission::Read),
            start_refusal: start_refusal(manifest, &starter),
        }))
    }

    /// Asks the CI ledger for the run. Asking again finds the run of the first time.
    pub(super) async fn start_build(
        &self,
        ctx: &Ctx<Self>,
        spec: &InstallationSpec,
        start: &RunStartRequest,
    ) -> Result<BranchOutcome> {
        // An extension may be installed on a project and on its repository, and the time comes for
        // both: they share the key.
        let asked_by = match start.principal {
            Some(_) => &self.id,
            None => &spec.extension_id,
        };
        let pool = ctx.inner().client_pool_name().map(str::to_owned);
        let reply = ci_ledger_handle(&ctx.client()?, &spec.repo_id, pool)?
            .send(StartCiRun {
                key: format!("{asked_by}:{}", start.job),
                project: start.project.clone(),
                pipeline: start.pipeline.clone(),
                principal: start.principal.clone(),
                inputs: start.inputs.clone(),
            })
            .await?;
        Ok(match reply {
            StartCiReply::Started { run_id } => BranchOutcome::Started { run_id },
            StartCiReply::Refused(message) => BranchOutcome::Refused {
                code: RefusalCode::Refused,
                message,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn manifest(builds: &str) -> Manifest {
        Manifest::parse(
            format!(
                r#"{{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                    "storage":{{"scope":"repo"}},"permissions":{{"builds":{builds}}}}}"#
            )
            .as_bytes(),
        )
        .expect("valid manifest")
    }

    #[test]
    fn a_timer_or_somebody_who_may_run_builds_starts_them() {
        let both = manifest(r#"["read","start"]"#);
        let person = Caller::user("acct_1");
        let extension = Caller {
            kind: CallerKind::Ext,
            ..Caller::user("ext")
        };
        let refusal = |viewer: &Caller, rights: &[&str]| {
            let held = Held::of(rights, "a", std::iter::empty());
            let grant = GitGrant {
                viewer,
                held: &held,
            };
            start_refusal(&both, &Starter::Person(&grant))
        };
        assert_eq!(refusal(&person, &["read", "write"]), None);
        assert_eq!(refusal(&person, &["read", BUILDS_RUN]), None);
        assert_eq!(refusal(&person, &["read"]).as_deref(), Some("write"));
        assert_eq!(refusal(&extension, &["write"]).as_deref(), Some("write"));
        assert_eq!(start_refusal(&both, &Starter::Timer), None);
        assert_eq!(
            start_refusal(&both, &Starter::Nobody).as_deref(),
            Some("write")
        );
        assert_eq!(
            start_refusal(&manifest(r#"["read"]"#), &Starter::Timer).as_deref(),
            Some("grant")
        );
    }

    #[test]
    fn a_pipeline_says_when_and_where_it_runs() {
        let project = ProjectInfo {
            name: "web".into(),
            ci_pipelines: vec!["nightly".into(), "deploy".into(), "deploy".into()],
            ci_schedules: BTreeMap::from([("nightly".into(), vec!["0 3 * * *".into()])]),
            ci_manual: vec!["deploy".into()],
            ci_environments: BTreeMap::from([("deploy".into(), "production".into())]),
            ..ProjectInfo::default()
        };
        let found = pipelines(project);
        let names: Vec<_> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["deploy", "nightly"]);
        assert!(found[0].manual && found[0].schedules.is_empty());
        assert_eq!(found[0].environment.as_deref(), Some("production"));
        assert!(!found[1].manual);
        assert_eq!(found[1].schedules, ["0 3 * * *"]);
    }
}
