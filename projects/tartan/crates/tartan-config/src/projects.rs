//! A repository's projects: the directories of its CUE module whose cuenv package names a
//! project (cuenv's `#Project` requires `name`), and each project's configuration.
//!
//! Discovery evaluates `package cuenv` in every directory of the module as cuenv does, and
//! exports only `name`. A project's configuration is its directory's `package tartan`, unified
//! with the root package's `projects` field; without a package of its own, the project is
//! configured with `projects` alone.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::inputs::PipelineInput;
use crate::{
    Config, ConfigError, ConfigFiles, LANGUAGE_VERSION, MODULE_FILE, PACKAGE, check_scope,
    classify, evaluate_module_package, language_version, newer, write,
};

/// The cuenv package projects are declared in.
const CUENV_PACKAGE: &str = "cuenv";

/// The file the forge adds to a project's directory when the root sets `projects`, so the
/// project's own package is unified with them as CUE unifies.
const DEFAULTS_FILE: &str = "zz_tartan_project_defaults.cue";

/// What the root's `package tartan` is renamed to while a project is evaluated. CUE unifies a
/// package with the same package in its ancestor directories, which would make the
/// repository's own configuration part of every project's; renamed, the root is imported for
/// its `projects` field alone.
const ROOT_PACKAGE: &str = "tartan_repository";

/// What another ancestor's `package tartan` (a project above this one) is renamed to, so it
/// is not part of this project's configuration.
const OTHER_PACKAGE: &str = "tartan_other_project";

static PROJECT_NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9._-]{0,99}$").expect("valid regex"));

/// What [`PROJECT_NAME`] allows, for people.
const NAME_RULE: &str = "lower-case letters, digits, '.', '_' and '-', starting with a letter or \
                         digit, at most 100";

/// Whether `name` can name a project: it is used in URLs and event data as it is.
pub fn valid_project_name(name: &str) -> bool {
    PROJECT_NAME.is_match(name)
}

/// One project of a repository.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Project {
    /// Its cuenv `name`, unique in the repository.
    pub name: String,
    /// Its directory, relative to the repository root, `""` for the root itself.
    pub root: String,
    /// Human-readable label, independent of the stable name.
    #[serde(
        default,
        rename = "displayName",
        skip_serializing_if = "Option::is_none"
    )]
    pub display_name: Option<String>,
    /// Optional group inherited from the cuenv package.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The cuenv pipelines only the forge runs: those whose providers include `tartan`.
    #[serde(default, rename = "ciPipelines", skip_serializing_if = "Vec::is_empty")]
    pub ci_pipelines: Vec<String>,
    /// The refs a push must change to run one of those pipelines, from its `when`: full names
    /// or globs of them. A pipeline that is not here runs for every branch and tag.
    #[serde(default, rename = "ciRefs", skip_serializing_if = "BTreeMap::is_empty")]
    pub ci_refs: BTreeMap<String, Vec<String>>,
    /// The `environment` of those pipelines that name one: a run starts only once an extension
    /// allows it there.
    #[serde(
        default,
        rename = "ciEnvironments",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ci_environments: BTreeMap<String, String>,
    /// The cron expressions of those pipelines whose `when` has a `scheduled`.
    #[serde(
        default,
        rename = "ciSchedules",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ci_schedules: BTreeMap<String, Vec<String>>,
    /// Those pipelines whose `when` has `manual`: people may start them.
    #[serde(default, rename = "ciManual", skip_serializing_if = "Vec::is_empty")]
    pub ci_manual: Vec<String>,
    /// What people may set when they start one of those, where it declares something.
    #[serde(
        default,
        rename = "ciInputs",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub ci_inputs: BTreeMap<String, Vec<PipelineInput>>,
}

/// The cuenv CI provider that marks a pipeline the forge runs itself.
const NATIVE_PROVIDER: &str = "tartan";

/// The cron expressions of a pipeline's `when`.
fn schedules(pipeline: &dyn rscue_core::ValueView) -> Vec<String> {
    use rscue_core::{ValueView, ValueViewExt};
    fn concrete(value: &dyn ValueView) -> &dyn ValueView {
        value.default_view().unwrap_or(value)
    }
    let Some(scheduled) = pipeline
        .lookup_field("when")
        .map(concrete)
        .and_then(|when| when.lookup_field("scheduled"))
        .map(concrete)
    else {
        return Vec::new();
    };
    scheduled
        .as_str()
        .map(str::to_owned)
        .into_iter()
        .chain(
            scheduled
                .iter_list()
                .filter_map(|item| concrete(item).as_str().map(str::to_owned)),
        )
        .collect()
}

/// The inputs of a pipeline whose `when` has `manual`, none when that is plain, or `None` when
/// people may not start it.
fn manual(pipeline: &dyn rscue_core::ValueView) -> Option<Vec<PipelineInput>> {
    use rscue_core::{ValueKind, ValueView, ValueViewExt};
    fn concrete(value: &dyn ValueView) -> &dyn ValueView {
        value.default_view().unwrap_or(value)
    }
    let value = pipeline
        .lookup_field("when")
        .map(concrete)
        .and_then(|when| when.lookup_field("manual"))
        .map(concrete)?;
    if value.kind() == ValueKind::Struct {
        let inputs = value
            .iter_fields()
            .filter(|(info, _)| !info.is_definition && !info.is_hidden)
            .map(|(info, declared)| PipelineInput::read(info.label, concrete(declared)));
        return Some(inputs.collect());
    }
    (value.as_bool() == Some(true)).then(Vec::new)
}

/// The refs a pipeline's `when` names, or `None` when it names none and so runs for all.
fn trigger_refs(pipeline: &dyn rscue_core::ValueView) -> Option<Vec<String>> {
    use rscue_core::{ValueKind, ValueView, ValueViewExt};
    fn concrete(value: &dyn ValueView) -> &dyn ValueView {
        value.default_view().unwrap_or(value)
    }
    let when = pipeline.lookup_field("when").map(concrete)?;
    let names = |field: &str, prefix: &str| -> Vec<String> {
        let Some(value) = when.lookup_field(field).map(concrete) else {
            return Vec::new();
        };
        value
            .as_str()
            .map(str::to_owned)
            .into_iter()
            .chain(
                value
                    .iter_list()
                    .filter_map(|item| concrete(item).as_str().map(str::to_owned)),
            )
            .map(|name| format!("{prefix}{name}"))
            .collect()
    };
    let mut refs = names("branch", "refs/heads/");
    refs.extend(names("tag", "refs/tags/"));
    if refs.is_empty() {
        return None;
    }
    // `true` or a struct of conditions. The schema's own `pullRequest?: bool | {…}` is found here
    // too when the pipeline does not set it, and is neither.
    let pull_request = when.lookup_field("pullRequest").map(concrete);
    if pull_request
        .is_some_and(|value| value.as_bool() == Some(true) || value.kind() == ValueKind::Struct)
    {
        refs.push("refs/heads/**".to_owned());
        // A commit from another repository, once somebody approved it.
        refs.push("refs/pulls/*/checks".to_owned());
    }
    refs.sort();
    refs.dedup();
    Some(refs)
}

/// What a pipeline the forge runs says about its runs.
struct NativePipeline {
    refs: Option<Vec<String>>,
    schedules: Vec<String>,
    manual: Option<Vec<PipelineInput>>,
    environment: Option<String>,
}

/// The pipelines of a cuenv project whose providers include [`NATIVE_PROVIDER`]. A pipeline's
/// own `providers` replaces `ci.providers`, as in cuenv; an empty list falls back to it.
/// Names that could not name a project are not run, as they reach URLs and event data; they
/// come second.
fn native_pipelines(
    project: &dyn rscue_core::ValueView,
) -> (BTreeMap<String, NativePipeline>, Vec<String>) {
    use rscue_core::{ValueView, ValueViewExt};
    fn concrete(value: &dyn ValueView) -> &dyn ValueView {
        value.default_view().unwrap_or(value)
    }
    fn providers(value: Option<&dyn ValueView>) -> Vec<String> {
        value
            .map(concrete)
            .map(|list| {
                list.iter_list()
                    .filter_map(|item| concrete(item).as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }
    let Some(ci) = project.lookup_field("ci").map(concrete) else {
        return Default::default();
    };
    let global = providers(ci.lookup_field("providers"));
    let Some(pipelines) = ci.lookup_field("pipelines").map(concrete) else {
        return Default::default();
    };
    let (named, skipped): (Vec<_>, Vec<_>) = pipelines
        .iter_fields()
        .filter(|(info, _)| !info.is_definition && !info.is_hidden)
        .filter(|(_, pipeline)| {
            let own = providers(concrete(*pipeline).lookup_field("providers"));
            let effective = if own.is_empty() { &global } else { &own };
            effective.iter().any(|provider| provider == NATIVE_PROVIDER)
        })
        .partition(|(info, _)| valid_project_name(&info.label));
    let found = named
        .into_iter()
        .map(|(info, pipeline)| {
            let pipeline = concrete(pipeline);
            let (schedules, manual) = (schedules(pipeline), manual(pipeline));
            let found = NativePipeline {
                // One that names only other ways to start runs for no push.
                refs: trigger_refs(pipeline)
                    .or_else(|| (manual.is_some() || !schedules.is_empty()).then(Vec::new)),
                schedules,
                manual,
                environment: pipeline
                    .lookup_field("environment")
                    .map(concrete)
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
            };
            (info.label, found)
        })
        .collect();
    let skipped = skipped.into_iter().map(|(info, _)| info.label).collect();
    (found, skipped)
}

/// A pipeline for the forge that it does not run, because of its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedPipeline {
    /// The cuenv `name` of its project.
    pub project: String,
    /// The project's directory, `""` for the root itself.
    pub root: String,
    /// Its name, cut to 100 characters and without control characters.
    pub pipeline: String,
    /// Why it does not run, for people.
    pub reason: String,
}

impl SkippedPipeline {
    fn new(project: &str, root: &str, label: &str) -> Self {
        let pipeline: String = label
            .chars()
            .filter(|c| !c.is_control())
            .take(100)
            .collect();
        let reason = format!(
            "Tartan does not run the pipeline {pipeline:?}, because of its name. A name has \
             {NAME_RULE}. Rename it in env.cue."
        );
        Self {
            project: project.to_owned(),
            root: root.to_owned(),
            pipeline,
            reason,
        }
    }
}

/// What discovery found: the projects, by name, and what kept other directories from being
/// projects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovered {
    /// The projects, sorted by name.
    pub projects: Vec<Project>,
    /// A problem for each directory left out: one that did not evaluate, a name that is not
    /// valid, or a name two directories declare. Each of `skipped` is one too.
    pub problems: Vec<String>,
    /// The projects' pipelines that the forge does not run, because of their names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedPipeline>,
}

/// Finds the projects of `files`, every CUE file of a module (see [`crate::load_tree`]). A
/// module with no `package cuenv` has none. Fails only when nothing could be evaluated; a
/// directory that fails on its own is a problem, and the others are still found.
pub async fn discover(files: ConfigFiles) -> Result<Discovered, ConfigError> {
    let dirs: BTreeSet<String> = files
        .package_dirs(CUENV_PACKAGE)
        .into_iter()
        .filter(|dir| crate::tree_wants(&format!("{dir}/env.cue")) || dir.is_empty())
        .collect();
    if dirs.is_empty() || !files.contains(MODULE_FILE) {
        return Ok(Discovered::default());
    }
    if let Some(declared) = files.get(MODULE_FILE).and_then(language_version)
        && newer(&declared, LANGUAGE_VERSION)
    {
        return Err(ConfigError::Invalid(format!(
            "{MODULE_FILE} declares CUE language version {declared}, newer than this forge \
             evaluates ({LANGUAGE_VERSION})"
        )));
    }
    tartan_telemetry::spawn_blocking_instrumented(move || discover_blocking(&files, &dirs))
        .await
        .map_err(|error| ConfigError::Evaluator(error.to_string()))?
}

fn discover_blocking(
    files: &ConfigFiles,
    dirs: &BTreeSet<String>,
) -> Result<Discovered, ConfigError> {
    let temp = tempfile::tempdir().map_err(|error| ConfigError::Evaluator(error.to_string()))?;
    for (path, contents) in files.iter() {
        write(temp.path(), path, contents)?;
    }
    use rscue_core::ValueView;
    let mut named: BTreeMap<String, Vec<Project>> = BTreeMap::new();
    let mut problems = Vec::new();
    let mut skipped = Vec::new();
    for dir in dirs {
        let shown = if dir.is_empty() {
            "the root"
        } else {
            dir.as_str()
        };
        let output = crate::evaluate_dir(&temp.path().join(dir), CUENV_PACKAGE);
        match output {
            Ok(output)
                if output
                    .value
                    .lookup_field("name")
                    .is_some_and(ValueView::is_bottom) =>
            {
                problems.push(format!("{shown}: the package cuenv did not evaluate"))
            }
            Err(e) => problems.push(format!("{shown}: {e}")),
            Ok(output) => match output
                .value
                .lookup_field("name")
                .and_then(ValueView::as_str)
            {
                Some(name) if valid_project_name(name) => {
                    let label = |field: &str| {
                        output
                            .value
                            .lookup_field(field)
                            .map(|v| v.default_view().unwrap_or(v))
                            .and_then(ValueView::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .map(str::to_owned)
                    };
                    let (pipelines, unnamed) = native_pipelines(&output.value);
                    skipped.extend(
                        unnamed
                            .iter()
                            .map(|label| SkippedPipeline::new(name, dir, label)),
                    );
                    named.entry(name.to_owned()).or_default().push(Project {
                        name: name.to_owned(),
                        root: dir.clone(),
                        display_name: label("displayName"),
                        group: label("group"),
                        ci_pipelines: pipelines.keys().cloned().collect(),
                        ci_refs: pipelines
                            .iter()
                            .filter_map(|(name, found)| Some((name.clone(), found.refs.clone()?)))
                            .collect(),
                        ci_schedules: pipelines
                            .iter()
                            .filter(|(_, found)| !found.schedules.is_empty())
                            .map(|(name, found)| (name.clone(), found.schedules.clone()))
                            .collect(),
                        ci_manual: pipelines
                            .iter()
                            .filter(|(_, found)| found.manual.is_some())
                            .map(|(name, _)| name.clone())
                            .collect(),
                        ci_inputs: pipelines
                            .iter()
                            .filter_map(|(name, found)| Some((name, found.manual.as_ref()?)))
                            .filter(|(_, inputs)| !inputs.is_empty())
                            .map(|(name, inputs)| (name.clone(), inputs.clone()))
                            .collect(),
                        ci_environments: pipelines
                            .into_iter()
                            .filter_map(|(name, found)| Some((name, found.environment?)))
                            .collect(),
                    });
                }
                Some(name) => problems.push(format!(
                    "{shown}: {name:?} is not a project name ({NAME_RULE})"
                )),
                // A `#Base`, or a package that is not a project.
                _ => {}
            },
        }
    }
    let mut projects = Vec::new();
    for (name, mut entries) in named {
        if entries.len() == 1 {
            projects.append(&mut entries);
        } else {
            let listed = entries
                .iter()
                .map(|entry| &entry.root)
                .map(|r| if r.is_empty() { "the root" } else { r.as_str() })
                .collect::<Vec<_>>()
                .join(", ");
            problems.push(format!(
                "{name:?} is the name of several directories ({listed}): none is a project"
            ));
        }
    }
    // A name that several directories declare is no project, so nothing of it could run.
    skipped.retain(|skipped| projects.iter().any(|p| p.name == skipped.project));
    problems.extend(
        skipped
            .iter()
            .map(|skipped| format!("{}: {}", skipped.project, skipped.reason)),
    );
    Ok(Discovered {
        projects,
        problems,
        skipped,
    })
}

/// The configuration of the project rooted at `root`: the `package tartan` in that directory,
/// unified with `defaults`, the repository's `projects` field. Without a package of its own,
/// the project's configuration is `defaults`, or nothing. A project's configuration sets no
/// signing rule.
pub async fn evaluate_project(
    files: ConfigFiles,
    root: &str,
    defaults: Option<Value>,
) -> Result<Config, ConfigError> {
    let own = !root.is_empty() && files.package_dirs(PACKAGE).contains(root);
    let config = if own {
        let Some(module) = files.module_path() else {
            return Err(ConfigError::Invalid(format!(
                "the package {PACKAGE} in {root} is not in a CUE module: commit {MODULE_FILE}"
            )));
        };
        let root = root.to_owned();
        tartan_telemetry::spawn_blocking_instrumented(move || {
            evaluate_project_blocking(&files, &root, &module, defaults.is_some())
        })
        .await
        .map_err(|error| ConfigError::Evaluator(error.to_string()))??
    } else {
        match defaults {
            Some(defaults) => check_scope(defaults, true)?,
            None => Config::default(),
        }
    };
    if config.inventory.is_some() {
        return Err(ConfigError::Invalid(
            "inventory: only a designated repository's root package may declare the forge tree"
                .into(),
        ));
    }
    if config.signing.is_some() {
        return Err(ConfigError::Invalid(
            "signing: the signing rule is the repository's, not a project's".into(),
        ));
    }
    if config.projects.is_some() {
        return Err(ConfigError::Invalid(
            "projects: only the repository's root package configures projects".into(),
        ));
    }
    if config.access.is_some() {
        return Err(ConfigError::Invalid(
            "access: who may do what is the repository's to say, not a project's".into(),
        ));
    }
    Ok(config)
}

fn evaluate_project_blocking(
    files: &ConfigFiles,
    root: &str,
    module: &str,
    defaults: bool,
) -> Result<Config, ConfigError> {
    let temp = tempfile::tempdir().map_err(|error| ConfigError::Evaluator(error.to_string()))?;
    let ancestors: BTreeSet<String> = {
        let mut dirs = BTreeSet::from([String::new()]);
        let mut dir = root;
        while let Some((parent, _)) = dir.rsplit_once('/') {
            dirs.insert(parent.to_owned());
            dir = parent;
        }
        dirs
    };
    for (path, contents) in files.iter() {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let renamed = (path.ends_with(".cue")
            && ancestors.contains(dir)
            && crate::files::package_of(contents).as_deref() == Some(PACKAGE))
        .then(|| {
            let to = if dir.is_empty() {
                ROOT_PACKAGE
            } else {
                OTHER_PACKAGE
            };
            crate::files::rename_package(contents, to)
        });
        write(temp.path(), path, renamed.as_deref().unwrap_or(contents))?;
    }
    if defaults {
        write(
            temp.path(),
            &format!("{root}/{DEFAULTS_FILE}"),
            &format!(
                "package {PACKAGE}\n\nimport tartan_repository \"{module}:{ROOT_PACKAGE}\"\n\n\
                 tartan_repository.projects\n"
            ),
        )?;
    }
    let target = temp.path().join(root);
    let value = evaluate_module_package(&target, PACKAGE).map_err(classify)?;
    check_scope(value, true)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MODULE: &str = "module: \"example.com/mono\"\nlanguage: version: \"v0.18.0\"\n";

    fn files(list: &[(&str, &str)]) -> ConfigFiles {
        ConfigFiles::from_iter(
            std::iter::once(&("cue.mod/module.cue", MODULE))
                .chain(list)
                .map(|(p, c)| ((*p).to_owned(), (*c).to_owned())),
        )
    }

    #[tokio::test]
    async fn finds_the_named_cuenv_packages() {
        let found = discover(files(&[
            // A `#Base` root: no name.
            ("env.cue", "package cuenv\nenv: FOO: \"bar\"\n"),
            (
                "apps/env.cue",
                "package cuenv\ngroup: *\"Applications\" | string\n",
            ),
            (
                "apps/chat/env.cue",
                "package cuenv\ndisplayName: \"Chat Room\"\nname: \"chat\"\nci: {\n\tproviders: [\"github\"]\n\tpipelines: {\n\t\tdefault: tasks: []\n\t\timage: {\n\t\t\tproviders: [\"tartan\"]\n\t\t\tenvironment: \"production\"\n\t\t\twhen: branch: [\"main\"]\n\t\t}\n\t\ttest: {\n\t\t\tproviders: [\"tartan\"]\n\t\t\twhen: {\n\t\t\t\tbranch: \"main\"\n\t\t\t\ttag: \"v*\"\n\t\t\t\tpullRequest: true\n\t\t\t}\n\t\t}\n\t\t_hidden: providers: [\"tartan\"]\n\t}\n}\n",
            ),
            (
                "apps/web/env.cue",
                "package cuenv\n_suffix: \"site\"\nname: \"web-\\(_suffix)\"\nci: {\n\tproviders: [\"tartan\"]\n\tpipelines: {\n\t\tdefault: providers: []\n\t\tgh: providers: [\"github\"]\n\t\tghRelease: providers: [\"github\"]\n\t\t\"Bad Name\": {}\n\t}\n}\n",
            ),
            ("apps/broken/env.cue", "package cuenv\nname: 1 & 2\n"),
            ("apps/BAD/env.cue", "package cuenv\nname: \"Not Valid\"\n"),
            ("a/env.cue", "package cuenv\nname: \"twice\"\n"),
            ("b/env.cue", "package cuenv\nname: \"twice\"\n"),
            ("apps/web/tartan.cue", "package tartan\n"),
            ("_hidden/env.cue", "package cuenv\nname: \"hidden\"\n"),
        ]))
        .await
        .expect("discovers");
        assert_eq!(
            found.projects,
            vec![
                Project {
                    name: "chat".into(),
                    root: "apps/chat".into(),
                    display_name: Some("Chat Room".into()),
                    group: Some("Applications".into()),
                    ci_pipelines: vec!["image".into(), "test".into()],
                    ci_refs: BTreeMap::from([
                        ("image".into(), vec!["refs/heads/main".into()]),
                        (
                            "test".into(),
                            vec![
                                "refs/heads/**".into(),
                                "refs/heads/main".into(),
                                "refs/pulls/*/checks".into(),
                                "refs/tags/v*".into(),
                            ],
                        ),
                    ]),
                    ci_environments: BTreeMap::from([("image".into(), "production".into())]),
                    ci_schedules: BTreeMap::new(),
                    ci_manual: Vec::new(),
                    ci_inputs: BTreeMap::new(),
                },
                Project {
                    name: "web-site".into(),
                    root: "apps/web".into(),
                    display_name: None,
                    group: Some("Applications".into()),
                    ci_pipelines: vec!["default".into()],
                    ci_refs: BTreeMap::new(),
                    ci_environments: BTreeMap::new(),
                    ci_schedules: BTreeMap::new(),
                    ci_manual: Vec::new(),
                    ci_inputs: BTreeMap::new(),
                },
            ]
        );
        let problems = found.problems.join("\n");
        assert!(problems.contains("apps/broken"), "{problems}");
        assert!(problems.contains("\"Not Valid\""), "{problems}");
        assert!(problems.contains("a, b"), "{problems}");
        assert!(
            problems.contains("web-site: Tartan does not run the pipeline \"Bad Name\""),
            "{problems}"
        );
        assert_eq!(found.problems.len(), 4, "{problems}");
        // `ghRelease` is GitHub's, whose names are its own matter.
        let [skipped] = found.skipped.as_slice() else {
            panic!("{:?}", found.skipped);
        };
        assert_eq!(
            (&*skipped.project, &*skipped.root, &*skipped.pipeline),
            ("web-site", "apps/web", "Bad Name")
        );
    }

    #[tokio::test]
    async fn schedules_and_manual_starts_are_found() {
        let found = discover(files(&[(
            "apps/chat/env.cue",
            r#"package cuenv
#Pipeline: {
	providers?: [...string]
	when?: {
		branch?: string | [...string]
		scheduled?: string | [...string]
		manual?: bool | {[string]: {
			description!: string
			required?:    bool
			default?:     string
			type?:        "string" | "boolean" | "choice" | "environment"
			options?: [...string]
		}}
	}
}
name: "chat"
ci: providers: ["tartan"]
ci: pipelines: [string]: #Pipeline
ci: pipelines: {
	nightly: when: scheduled: "17 5 * * *"
	both: when: {
		branch: "main"
		scheduled: ["0 6 * * 1", "0 6 * * 4"]
		manual: true
	}
	hand: when: manual: {
		track: {
			description: "Where it goes"
			type:        "choice"
			default:     "internal"
			options: ["internal", "beta"]
		}
		reason: {
			description: "Why"
			required:    true
		}
	}
	push: when: branch: "main"
}
"#,
        )]))
        .await
        .expect("discovers");
        let project = &found.projects[0];
        assert_eq!(
            project.ci_schedules,
            BTreeMap::from([
                ("both".into(), vec!["0 6 * * 1".into(), "0 6 * * 4".into()]),
                ("nightly".into(), vec!["17 5 * * *".into()]),
            ])
        );
        assert_eq!(project.ci_manual, ["both", "hand"]);
        let track = PipelineInput {
            name: "track".into(),
            description: "Where it goes".into(),
            kind: "choice".into(),
            default: Some("internal".into()),
            required: false,
            options: vec!["internal".into(), "beta".into()],
        };
        let reason = PipelineInput {
            name: "reason".into(),
            description: "Why".into(),
            kind: "string".into(),
            required: true,
            ..PipelineInput::default()
        };
        assert_eq!(
            project.ci_inputs,
            BTreeMap::from([("hand".into(), vec![track, reason])])
        );
        // Without a branch, no push runs them.
        assert_eq!(
            project.ci_refs,
            BTreeMap::from([
                ("both".into(), vec!["refs/heads/main".into()]),
                ("hand".into(), Vec::new()),
                ("nightly".into(), Vec::new()),
                ("push".into(), vec!["refs/heads/main".into()]),
            ])
        );
    }

    #[tokio::test]
    async fn a_field_the_schema_only_allows_starts_nothing() {
        let found = discover(files(&[(
            "apps/chat/env.cue",
            "package cuenv\n#Pipeline: {\n\tproviders?: [...string]\n\twhen?: {\n\t\tbranch?: string | [...string]\n\t\ttag?: string | [...string]\n\t\tpullRequest?: bool | {paths: [...string]}\n\t}\n\tenvironment?: string\n}\nname: \"chat\"\nci: pipelines: [string]: #Pipeline\nci: pipelines: image: {\n\tproviders: [\"tartan\"]\n\twhen: branch: [\"main\"]\n}\nci: pipelines: docs: {\n\tproviders: [\"tartan\"]\n\twhen: {\n\t\tbranch: \"main\"\n\t\tpullRequest: paths: [\"docs/**\"]\n\t}\n}\n",
        )]))
        .await
        .expect("discovers");
        assert!(found.projects[0].ci_environments.is_empty());
        assert_eq!(
            found.projects[0].ci_refs,
            BTreeMap::from([
                (
                    "docs".into(),
                    vec![
                        "refs/heads/**".into(),
                        "refs/heads/main".into(),
                        "refs/pulls/*/checks".into(),
                    ],
                ),
                ("image".into(), vec!["refs/heads/main".into()]),
            ])
        );
    }

    #[tokio::test]
    async fn a_module_without_cuenv_has_no_projects() {
        let found = discover(files(&[("tartan.cue", "package tartan\n")]))
            .await
            .expect("discovers");
        assert_eq!(found, Discovered::default());
    }

    const ROOT: &str = r#"package tartan

extensions: "issues.tartan.rawkode.academy": version: "0.10.0"

projects: extensions: "issues.tartan.rawkode.academy": {
	version: *"0.10.0" | string
	settings: properties: {}
}
"#;

    #[tokio::test]
    async fn projects_take_the_defaults_and_add_their_own() {
        let repo = files(&[
            ("tartan.cue", ROOT),
            ("apps/chat/env.cue", "package cuenv\nname: \"chat\"\n"),
            (
                "apps/web/tartan.cue",
                "package tartan\nextensions: \"kanban.tartan.rawkode.academy\": version: \"0.4.1\"\n",
            ),
            (
                "apps/old/tartan.cue",
                "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"0.9.0\"\n",
            ),
        ]);
        let root = crate::evaluate(repo.clone()).await.expect("root evaluates");
        assert_eq!(root.extensions.len(), 1);
        let defaults = root.projects.clone();
        assert!(defaults.is_some());

        let chat = evaluate_project(repo.clone(), "apps/chat", defaults.clone())
            .await
            .expect("chat");
        assert_eq!(
            chat.extensions["issues.tartan.rawkode.academy"].version,
            "0.10.0"
        );

        let web = evaluate_project(repo.clone(), "apps/web", defaults.clone())
            .await
            .expect("web");
        assert_eq!(
            web.extensions.keys().collect::<Vec<_>>(),
            vec![
                "issues.tartan.rawkode.academy",
                "kanban.tartan.rawkode.academy"
            ]
        );
        assert_eq!(
            web.extensions["issues.tartan.rawkode.academy"].settings,
            json!({"properties": {}})
        );

        // A default yields to the project's own concrete value.
        let old = evaluate_project(repo.clone(), "apps/old", defaults.clone())
            .await
            .expect("old");
        assert_eq!(
            old.extensions["issues.tartan.rawkode.academy"].version,
            "0.9.0"
        );

        let bare = evaluate_project(repo, "apps/chat", None)
            .await
            .expect("no defaults");
        assert!(bare.extensions.is_empty());
    }

    #[tokio::test]
    async fn a_project_cannot_contradict_a_concrete_default() {
        let repo = files(&[
            (
                "tartan.cue",
                "package tartan\nprojects: extensions: \"issues.tartan.rawkode.academy\": version: \"0.10.0\"\n",
            ),
            (
                "apps/web/tartan.cue",
                "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"0.9.0\"\n",
            ),
        ]);
        let defaults = crate::evaluate(repo.clone()).await.expect("root").projects;
        let error = evaluate_project(repo, "apps/web", defaults)
            .await
            .expect_err("conflict")
            .to_string();
        assert!(error.contains("conflicting values"), "{error}");
    }

    #[tokio::test]
    async fn signing_and_nested_projects_belong_to_the_repository() {
        let repo = files(&[(
            "apps/web/tartan.cue",
            "package tartan\nsigning: require: [{refs: [\"refs/heads/main\"]}]\n",
        )]);
        let error = evaluate_project(repo, "apps/web", None)
            .await
            .expect_err("signing")
            .to_string();
        assert!(error.contains("signing"), "{error}");

        let repo = files(&[("apps/web/tartan.cue", "package tartan\naccess: users: {}\n")]);
        let error = evaluate_project(repo, "apps/web", None)
            .await
            .expect_err("access")
            .to_string();
        assert!(error.contains("access"), "{error}");

        let error = crate::evaluate(files(&[(
            "tartan.cue",
            "package tartan\nprojects: projects: {}\n",
        )]))
        .await
        .expect_err("nested")
        .to_string();
        assert!(error.contains("projects.projects"), "{error}");
    }
}
