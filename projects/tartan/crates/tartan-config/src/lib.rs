//! CUE configuration, evaluated natively: what `cue export` gives is what the forge applies.
//!
//! - A repository's configuration is the CUE package `tartan` in its root directory. [`load`]
//!   reads what the package needs from a [`ConfigSource`]; [`evaluate`] evaluates exactly those
//!   files and checks the exported value's shape.
//! - The deployment's configuration is the CUE package `forge` named by `TARTAN_CONFIG`; see
//!   [`deployment`].
//!
//! ```cue
//! package tartan
//!
//! import "tartan.rawkode.academy/issues"
//!
//! extensions: "issues.tartan.rawkode.academy": issues.#Extension & {
//!     settings: properties: status: {kind: "select", options: ["todo", "done"]}
//! }
//! ```
//!
//! Every root `*.cue` file declaring `package tartan` is part of it, evaluated as `cue export`
//! evaluates a package directory of a module: the repository's `cue.mod/module.cue` is required,
//! packages elsewhere in the module can be imported, files embedded with `@embed` are read from
//! the repository, and dependencies on other modules resolve through the registry in the
//! process's `CUE_REGISTRY`, which is the forge's own. Nothing is added to the files a repository
//! commits, so `cue export` against the same registry gives the same value. A root `package
//! tartan` without `cue.mod/module.cue` is refused: the evaluator only evaluates inside a module,
//! and the forge supplies none of its own.
//!
//! `cue export` refuses a value that is not concrete, such as `string` or a disjunction without
//! a default. The evaluator exports such a value as `null`, so the forge refuses every `null` in
//! the package's value: an explicit `null` cannot be told apart from a value that is not
//! concrete, and leaving a field out says the same thing.
//!
//! After evaluation, the exported value must have the shape the forge applies: `extensions` maps
//! an extension id to an entry with a semver `version`, optional object `settings`, and
//! optionally `id` repeating the key. Any other key in an entry is refused, which keeps typos
//! from being silently ignored. An optional top-level `signing` is the repository's signing rule
//! ([`signing`]); it is checked whether or not `extensions` is present. An optional top-level
//! `access` says who else may do what in the repository ([`access`]).

pub mod access;
mod ci_deployment;
pub mod deployment;
pub mod did;
pub mod file_signing;
mod files;
pub mod identity_ref;
pub mod inputs;
pub mod issues;
mod projects;
mod providers;
pub mod remotes;
pub mod secret_backends;
pub mod signing;
mod telemetry;

use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::files::{
    ConfigFiles, ConfigSource, DirEntry, DirProviderSchemaCache, EnvProviderSchemaCache, LIMITS,
    Limits, NoopProviderSchemaCache, ProviderSchemaCache, TREE_LIMITS, load, load_tree,
    load_tree_with_cache, tree_wants,
};
pub use crate::projects::{
    Discovered, Project, SkippedPipeline, discover, evaluate_project, valid_project_name,
};

/// The CUE package a repository's configuration is.
pub const PACKAGE: &str = "tartan";

/// The file that makes a directory a CUE module.
pub(crate) const MODULE_FILE: &str = "cue.mod/module.cue";

/// The newest CUE language version the evaluator (rscue, CUE v0.18) takes. The evaluator
/// leaves out a package whose module declares a newer one without saying why, so the forge
/// checks it first and says so.
pub const LANGUAGE_VERSION: &str = "v0.18.0";

static LANGUAGE_FIELD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)\blanguage\s*:\s*(?:\{[^}]*?\bversion|version)\s*:\s*"([^"]+)""#)
        .expect("valid regex")
});

/// The language version `cue.mod/module.cue` declares.
pub(crate) fn language_version(module: &str) -> Option<String> {
    LANGUAGE_FIELD
        .captures(module)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
}

/// Whether semantic version `a` is newer than `b`, by major, minor and patch.
pub(crate) fn newer(a: &str, b: &str) -> bool {
    let parse = |v: &str| -> Option<(u64, u64, u64)> {
        let core = v.strip_prefix('v')?.split(['-', '+']).next()?;
        let mut parts = core.split('.').map(str::parse::<u64>);
        Some((
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        ))
    };
    matches!((parse(a), parse(b)), (Some(a), Some(b)) if a > b)
}

/// The inventory in the root `tartan` package. Omission always preserves existing data.
/// Path, subscriber and placement semantics are shared with the forge's API planner.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Inventory {
    /// Full paths to groups.
    pub groups: Vec<String>,
    /// Full paths to repositories.
    pub repositories: Vec<String>,
    /// Explicit `group/path` or `repo/path` placement rules, excluding inherited rules.
    pub placements: BTreeMap<String, String>,
    /// Names and event patterns of store subscribers.
    pub subscribers: BTreeMap<String, String>,
    /// Explicitly remove these placement overrides. Existing actors keep their pool.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reset_placements: Vec<String>,
    /// Stop future delivery without dropping the subscriber's stored events.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stop_subscribers: Vec<String>,
}

/// An evaluated configuration.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Forge-wide declarations. Only an explicitly trusted repository may apply them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inventory: Option<Inventory>,
    /// Only forge readers may browse this repository.
    #[serde(default)]
    pub private: bool,
    /// Optional branding image URL from `tartan.cue`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Each extension the configuration installs, by id.
    #[serde(default)]
    pub extensions: BTreeMap<String, ExtensionEntry>,
    /// The signing rule, when the configuration sets `signing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signing: Option<signing::SigningRule>,
    /// Who else may do what in the repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access: Option<access::Access>,
    /// The `projects` field: what every project of the repository is configured with before
    /// its own package (see [`evaluate_project`]). It is not part of the repository's own
    /// configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Value>,
}

/// One extension's entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExtensionEntry {
    /// The version to install (semver, without a leading `v`).
    pub version: String,
    /// The settings, a JSON object.
    pub settings: Value,
}

/// Why a configuration was not applied.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The CUE does not evaluate, its value has the wrong shape, or it is too large. Evaluating
    /// the same commit again gives the same answer, so the configuration is refused.
    #[error("{0}")]
    Invalid(String),
    /// The evaluator, the repository's source or the registry failed. Evaluating the same commit
    /// later may succeed.
    #[error("the configuration could not be evaluated: {0}")]
    Evaluator(String),
}

impl ConfigError {
    /// Whether evaluating the same commit again may give another answer.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::Evaluator(_))
    }
}

/// Evaluates `files`, a repository's configuration package and what it imports. A root with no
/// `package tartan` file is the empty configuration, which installs nothing.
#[tracing::instrument(skip(files))]
pub async fn evaluate(files: ConfigFiles) -> Result<Config, ConfigError> {
    if !files.has_root_package(PACKAGE) {
        return Ok(Config::default());
    }
    if !files.contains(MODULE_FILE) {
        return Err(ConfigError::Invalid(format!(
            "the package {PACKAGE} is not in a CUE module: commit {MODULE_FILE} (`cue mod init`) \
             beside it, as `cue export` of the package with its imports needs"
        )));
    }
    if let Some(declared) = files.get(MODULE_FILE).and_then(language_version)
        && newer(&declared, LANGUAGE_VERSION)
    {
        return Err(ConfigError::Invalid(format!(
            "{MODULE_FILE} declares CUE language version {declared}, newer than this forge \
             evaluates ({LANGUAGE_VERSION})"
        )));
    }
    tartan_telemetry::spawn_blocking_instrumented(move || evaluate_blocking(&files))
        .await
        .map_err(|error| ConfigError::Evaluator(error.to_string()))?
}

fn evaluate_blocking(files: &ConfigFiles) -> Result<Config, ConfigError> {
    let dir = tempfile::tempdir().map_err(|error| ConfigError::Evaluator(error.to_string()))?;
    for (path, contents) in files.iter() {
        write(dir.path(), path, contents)?;
    }
    let value = evaluate_module_package(dir.path(), PACKAGE).map_err(classify)?;
    check(value)
}

/// Fragments of the evaluator's messages that say the registry could not be reached or failed,
/// rather than that it answered: a module it does not hold is a 404, which is final.
const TRANSIENT_REGISTRY_FAILURES: &[&str] = &[
    "connection refused",
    "connection reset",
    "i/o timeout",
    "context deadline exceeded",
    "TLS handshake timeout",
    "500 Internal Server Error",
    "502 Bad Gateway",
    "503 Service Unavailable",
    "504 Gateway Timeout",
    "429 Too Many Requests",
];

/// Sorts an evaluation failure: one the registry caused by failing may not recur, any other
/// will.
pub(crate) fn classify(message: String) -> ConfigError {
    if TRANSIENT_REGISTRY_FAILURES
        .iter()
        .any(|fragment| message.contains(fragment))
    {
        ConfigError::Evaluator(message)
    } else {
        ConfigError::Invalid(message)
    }
}

/// Export one concrete package, preserving CUE paths in configuration errors.
#[tracing::instrument(skip(dir), fields(package))]
pub(crate) fn evaluate_module_package(dir: &Path, package: &str) -> Result<Value, String> {
    let output = evaluate_dir(dir, package)?;
    let json = rscue_export::export_json(&output.value).map_err(|error| {
        if error.is_incomplete()
            && let Some(path) = error.path()
        {
            return format!("{path} is not concrete");
        }
        error.to_string()
    })?;
    serde_json::from_str(&json).map_err(|e| e.to_string())
}

/// Wall-clock timeout for a single CUE package evaluation so pathological or untrusted CUE
/// cannot pin worker threads indefinitely.
pub const EVAL_TIMEOUT: Duration = Duration::from_secs(30);

#[tracing::instrument(skip(dir), fields(package))]
fn evaluate_dir(dir: &Path, package: &str) -> Result<rscue_evaluator::EvalOutput, String> {
    evaluate_dir_with_timeout(dir, package, EVAL_TIMEOUT)
}

fn evaluate_dir_with_timeout(
    dir: &Path,
    package: &str,
    timeout: Duration,
) -> Result<rscue_evaluator::EvalOutput, String> {
    let dir = dir.to_path_buf();
    let package_owned = package.to_owned();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("tartan-cue-eval".to_owned())
        .spawn(move || {
            let options = rscue_evaluator::EvalOptions::new().with_package(&package_owned);
            let outcome = rscue_evaluator::CueEvaluator::new()
                .eval_dir(&dir, &[&format!(".:{package_owned}")], &options)
                .map_err(|e| e.to_string())
                .and_then(|result| {
                    if result.has_errors() {
                        let problems = result
                            .diagnostics
                            .iter()
                            .chain(result.value.diagnostics())
                            .map(|d| d.message.as_str())
                            .take(5)
                            .collect::<Vec<_>>()
                            .join("; ");
                        return Err(format!(
                            "the package {package_owned} did not evaluate: {problems}"
                        ));
                    }
                    Ok(result)
                });
            let _ = tx.send(outcome);
        })
        .map_err(|e| format!("could not spawn CUE evaluation thread: {e}"))?;

    match rx.recv_timeout(timeout) {
        Ok(outcome) => outcome,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(format!(
            "the package {package} evaluation timed out after {}ms",
            timeout.as_millis()
        )),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(format!(
            "the package {package} evaluation thread terminated unexpectedly"
        )),
    }
}

/// The path of the first `null` in `value`, written as CUE writes a path (`a.b[0]."c.d"`), if
/// there is one. The evaluator exports a value that is not concrete as `null`.
pub(crate) fn first_null(value: &Value) -> Option<String> {
    fn label(name: &str) -> String {
        let plain = name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_' || c == '$')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
        if plain {
            name.to_owned()
        } else {
            serde_json::to_string(name).unwrap_or_else(|_| name.to_owned())
        }
    }
    fn walk(value: &Value, path: &mut String) -> bool {
        match value {
            Value::Null => true,
            Value::Array(items) => items.iter().enumerate().any(|(index, item)| {
                let length = path.len();
                path.push_str(&format!("[{index}]"));
                let found = walk(item, path);
                if !found {
                    path.truncate(length);
                }
                found
            }),
            Value::Object(fields) => fields.iter().any(|(name, field)| {
                let length = path.len();
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(&label(name));
                let found = walk(field, path);
                if !found {
                    path.truncate(length);
                }
                found
            }),
            _ => false,
        }
    }
    let mut path = String::new();
    walk(value, &mut path).then_some(path)
}

static EXTENSION_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9._-]{0,63}$").expect("valid regex"));
static SEMVER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$",
    )
    .expect("valid regex")
});

/// The file types a configured image may be, by extension.
pub const IMAGE_EXTENSIONS: [&str; 7] = ["svg", "png", "jpg", "jpeg", "gif", "webp", "avif"];

/// Whether `path` names an image file in the repository, relative to the configuration's
/// directory: `/`-separated segments with no `.`, `..` or empty one, ending in one of
/// [`IMAGE_EXTENSIONS`].
pub fn valid_image_path(path: &str) -> bool {
    let image = path
        .rsplit_once('.')
        .is_some_and(|(_, extension)| IMAGE_EXTENSIONS.contains(&extension));
    image
        && path.len() <= 512
        && !path.contains(['\\', ':', '?', '#'])
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."))
}

/// Checks an exported configuration's shape and reads it.
pub fn check(value: Value) -> Result<Config, ConfigError> {
    check_scope(value, false)
}

fn check_scope(value: Value, project: bool) -> Result<Config, ConfigError> {
    let invalid = |message: String| Err(ConfigError::Invalid(message));
    if let Some(path) = first_null(&value) {
        return invalid(format!(
            "{} is not concrete or is null: give it a value, or leave the field out",
            if path.is_empty() {
                "the package tartan"
            } else {
                path.as_str()
            }
        ));
    }
    let Value::Object(mut root) = value else {
        return invalid("the package tartan is not a struct".into());
    };
    let inventory = root
        .remove("inventory")
        .map(|value| {
            if !value.is_object() {
                return Err(ConfigError::Invalid("inventory is not a struct".into()));
            }
            serde_json::from_value(value)
                .map_err(|error| ConfigError::Invalid(format!("inventory: {error}")))
        })
        .transpose()?;
    let mut config = Config {
        inventory,
        ..Config::default()
    };
    if let Some(private) = root.remove("private") {
        let Value::Bool(private) = private else {
            return invalid("private must be a boolean".into());
        };
        config.private = private;
    }
    if let Some(projects) = root.remove("projects") {
        if !projects.is_object() {
            return invalid("projects is not a struct".into());
        }
        // Checked as a project's configuration would be, so a mistake shows on the commit.
        let defaults = check_scope(projects.clone(), true)?;
        if defaults.signing.is_some() {
            return invalid("projects.signing: the signing rule is the repository's".into());
        }
        if defaults.projects.is_some() {
            return invalid("projects.projects: projects do not nest".into());
        }
        if defaults.access.is_some() {
            return invalid("projects.access: access is the repository's".into());
        }
        config.projects = Some(projects);
    }
    if let Some(image) = root.remove("image") {
        match image {
            Value::String(path) if valid_image_path(&path) => config.image = Some(path),
            _ => {
                return invalid(format!(
                    "image must be the path of an image file in the repository, relative to this \
                     directory, such as \"assets/logo.svg\" ({})",
                    IMAGE_EXTENSIONS.join(", ")
                ));
            }
        }
    }
    if let Some(signing) = root.remove("signing") {
        config.signing = Some(signing::check(signing)?);
    }
    if let Some(value) = root.remove("access") {
        config.access = Some(access::check(value)?);
    }
    let extensions = match root.remove("extensions") {
        None => None,
        Some(Value::Object(extensions)) => Some(extensions),
        Some(_) => return invalid("extensions is not a struct".into()),
    };
    if root.contains_key("mirrors") {
        return invalid(
            "\"mirrors\" is not a setting: list mirrors in the settings of the Mirrors extension, \
             extensions: \"mirrors.tartan.rawkode.academy\": settings: mirrors"
                .into(),
        );
    }
    if let Some(key) = root.keys().next() {
        return invalid(format!(
            "{key:?} is not a setting: the package {PACKAGE} has private, image, extensions, \
             signing, access, inventory and projects"
        ));
    }
    let Some(extensions) = extensions else {
        return Ok(config);
    };
    for (id, entry) in extensions {
        if !EXTENSION_ID.is_match(&id) {
            return invalid(format!("{id:?} is not an extension id"));
        }
        let Value::Object(mut entry) = entry else {
            return invalid(format!("extensions.{id:?} is not a struct"));
        };
        match entry.remove("id") {
            None => {}
            Some(Value::String(named)) if named == id => {}
            Some(other) => {
                return invalid(format!("extensions.{id:?} has id {other}, not its own key"));
            }
        }
        let version = match entry.remove("version") {
            Some(Value::String(version)) if SEMVER.is_match(&version) => version,
            None => {
                return invalid(format!("extensions.{id:?} has no version"));
            }
            Some(other) => {
                return invalid(format!(
                    "extensions.{id:?} has version {other}, not a semver version such as \"1.2.0\""
                ));
            }
        };
        let settings = match entry.remove("settings") {
            None => Value::Object(serde_json::Map::new()),
            Some(settings @ Value::Object(_)) => settings,
            Some(other) => {
                return invalid(format!(
                    "extensions.{id:?}.settings is {other}, not a struct"
                ));
            }
        };
        if let Some(key) = entry.keys().next() {
            return invalid(format!(
                "extensions.{id:?} has {key:?}: an entry has only id, version and settings"
            ));
        }
        if id == issues::ID {
            issues::check(&settings, project)?;
        }
        config
            .extensions
            .insert(id, ExtensionEntry { version, settings });
    }
    Ok(config)
}

pub(crate) fn write(dir: &Path, name: &str, contents: &str) -> Result<(), ConfigError> {
    if name.is_empty() || name.contains('\0') || name.contains('\\') {
        return Err(ConfigError::Invalid(format!(
            "invalid relative path {name:?}"
        )));
    }
    let rel = Path::new(name);
    if rel.is_absolute()
        || !rel
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(ConfigError::Invalid(format!(
            "path {name:?} must be strictly relative without '.' or '..' segments"
        )));
    }
    let path = dir.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| ConfigError::Evaluator(e.to_string()))?;
    }
    std::fs::write(&path, contents).map_err(|error| ConfigError::Evaluator(error.to_string()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const MODULE: &str = "module: \"example.com/acme\"\nlanguage: version: \"v0.14.1\"\n";

    /// A repository: a module holding `list`.
    fn files(list: &[(&str, &str)]) -> ConfigFiles {
        ConfigFiles::from_iter(
            std::iter::once(&("cue.mod/module.cue", MODULE))
                .chain(list)
                .map(|(p, c)| ((*p).to_owned(), (*c).to_owned())),
        )
    }

    fn one(source: &str) -> ConfigFiles {
        files(&[("tartan.cue", source)])
    }

    /// A module declaring `language` version `version`, beside a cuenv `env.cue` as in the
    /// rawkode-academy monorepo.
    fn declaring(version: &str) -> ConfigFiles {
        ConfigFiles::from_iter([
            (
                "cue.mod/module.cue".to_owned(),
                format!("module: \"example.com/acme\"\nlanguage: version: \"{version}\"\n"),
            ),
            ("env.cue".to_owned(), "package cuenv\nname: \"acme\"\n".to_owned()),
            (
                "tartan.cue".to_owned(),
                "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"0.10.0\"\n"
                    .to_owned(),
            ),
        ])
    }

    #[tokio::test]
    async fn evaluates_modules_declaring_cue_v0_18() {
        let config = evaluate(declaring("v0.18.0")).await.expect("valid");
        assert_eq!(
            config.extensions["issues.tartan.rawkode.academy"].version,
            "0.10.0"
        );
    }

    #[tokio::test]
    async fn refuses_a_language_version_newer_than_the_evaluator() {
        let error = evaluate(declaring("v0.99.0"))
            .await
            .expect_err("too new")
            .to_string();
        assert!(error.contains("v0.99.0"), "{error}");
    }

    #[test]
    fn reads_the_declared_language_version() {
        assert_eq!(
            language_version("language: version: \"v0.14.1\"\n").as_deref(),
            Some("v0.14.1")
        );
        assert_eq!(
            language_version("module: \"a.b/c\"\nlanguage: {\n\tversion: \"v0.18.0\"\n}\n")
                .as_deref(),
            Some("v0.18.0")
        );
        assert!(newer("v0.19.0", LANGUAGE_VERSION));
        assert!(!newer("v0.18.0", LANGUAGE_VERSION));
        assert!(!newer("v0.18.0-rc.1", LANGUAGE_VERSION));
    }

    #[tokio::test]
    async fn reads_an_image_path_and_rejects_anything_else() {
        let config = evaluate(one(r#"package tartan
image: "assets/tartan.svg"
"#))
        .await
        .expect("valid image path");
        assert_eq!(config.image.as_deref(), Some("assets/tartan.svg"));

        for image in [
            r#""https://example.com/tartan.svg""#,
            r#""/tartan.svg""#,
            r#""../tartan.svg""#,
            r#""assets//tartan.svg""#,
            r#""tartan.txt""#,
            "42",
        ] {
            let error = evaluate(one(&format!("package tartan\nimage: {image}\n")))
                .await
                .expect_err("invalid image path")
                .to_string();
            assert!(error.contains("image"), "{error}");
        }
    }

    #[tokio::test]
    async fn evaluates_entries() {
        let config = evaluate(one(r#"package tartan

let options = ["todo", "doing", "done"]

#Issues: {id: "issues.tartan.rawkode.academy", version: "0.5.0", settings: {...}}

extensions: "issues.tartan.rawkode.academy": #Issues & {
	settings: fields: status: {type: "select", "options": options, default: options[0]}
}
extensions: "kanban.tartan.rawkode.academy": version: "0.2.0"
"#))
        .await
        .expect("valid");
        let issues = &config.extensions["issues.tartan.rawkode.academy"];
        assert_eq!(issues.version, "0.5.0");
        assert_eq!(issues.settings["fields"]["status"]["default"], "todo");
        let kanban = &config.extensions["kanban.tartan.rawkode.academy"];
        assert_eq!(kanban.version, "0.2.0");
        assert_eq!(kanban.settings, json!({}));
    }

    #[tokio::test]
    async fn several_files_make_one_package_and_other_packages_are_ignored() {
        let config = evaluate(files(&[
            (
                "issues.cue",
                "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"0.5.0\"\n",
            ),
            (
                "kanban.cue",
                "package tartan\nextensions: \"kanban.tartan.rawkode.academy\": version: \"0.2.0\"\n",
            ),
            ("env.cue", "package cuenv\nenv: FOO: \"bar\"\n"),
        ]))
        .await
        .expect("valid");
        let ids: Vec<&str> = config.extensions.keys().map(String::as_str).collect();
        assert_eq!(
            ids,
            vec![
                "issues.tartan.rawkode.academy",
                "kanban.tartan.rawkode.academy"
            ]
        );
    }

    #[tokio::test]
    async fn imports_packages_of_the_module() {
        let config = evaluate(files(&[
            (
                "tartan.cue",
                "package tartan\n\nimport defs \"example.com/acme/config/fields\"\n\nextensions: \"issues.tartan.rawkode.academy\": {version: \"0.5.0\", settings: fields: defs.all}\n",
            ),
            (
                "config/fields/fields.cue",
                "package fields\nall: owner: type: \"text\"\n",
            ),
        ]))
        .await
        .expect("valid");
        assert_eq!(
            config.extensions["issues.tartan.rawkode.academy"].settings["fields"]["owner"]["type"],
            "text"
        );
    }

    #[tokio::test]
    async fn embeds_files_of_the_module() {
        let config = evaluate(files(&[
            (
                "tartan.cue",
                "@extern(embed)\n\npackage tartan\n\nextensions: \"issues.tartan.rawkode.academy\": {version: \"0.6.0\", settings: properties: _ @embed(file=\"config/properties.json\")}\n",
            ),
            ("config/properties.json", r#"{"due": {"kind": "date"}}"#),
        ]))
        .await
        .expect("valid");
        assert_eq!(
            config.extensions["issues.tartan.rawkode.academy"].settings["properties"]["due"]["kind"],
            "date"
        );
    }

    #[tokio::test]
    async fn no_tartan_package_installs_nothing() {
        assert_eq!(
            evaluate(ConfigFiles::default()).await.expect("valid"),
            Config::default()
        );
        let other = files(&[("env.cue", "package cuenv\nenv: {}\n")]);
        assert_eq!(evaluate(other).await.expect("valid"), Config::default());
        let empty = one("package tartan\n");
        assert_eq!(evaluate(empty).await.expect("valid"), Config::default());
    }

    #[tokio::test]
    async fn refuses_what_does_not_fit() {
        let bad = [
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"latest\"\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"v1.0.0\"\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": settings: {}\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": {version: \"1.0.0\", colour: \"red\"}\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": {version: \"1.0.0\", settings: [1]}\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": {id: \"kanban.tartan.rawkode.academy\", version: \"1.0.0\"}\n",
            "package tartan\nextensions: \"Bad Id\": version: \"1.0.0\"\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"1.0.0\" & \"2.0.0\"\n",
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: string\n",
            "package tartan\nextensions: [1]\n",
            "package tartan\nthis is not cue\n",
        ];
        for source in bad {
            let error = evaluate(one(source)).await.expect_err(source);
            assert!(!error.is_transient(), "{source}: {error}");
        }
    }

    #[tokio::test]
    async fn refuses_values_that_are_not_concrete_as_cue_export_does() {
        let entry = |settings: &str| {
            format!(
                "package tartan\nextensions: \"kanban.tartan.rawkode.academy\": {{version: \"0.3.0\", settings: {settings}}}\n"
            )
        };
        for (settings, path) in [
            ("{x: string}", "settings.x"),
            ("{x: >5}", "settings.x"),
            ("{x!: string}", "settings.x"),
            ("{x: {b: \"x\"} | {b: \"y\"}}", "settings.x"),
            ("{x: [string, ...string]}", "settings.x[0]"),
            (
                "{boards: t: {name: \"T\", columns: _}}",
                "settings.boards.t.columns",
            ),
            ("{\"a b\": null}", "settings.\"a b\""),
        ] {
            let error = evaluate(one(&entry(settings)))
                .await
                .expect_err(settings)
                .to_string();
            assert!(
                error.contains(&format!(
                    "extensions.\"kanban.tartan.rawkode.academy\".{path} is not concrete"
                )),
                "{settings}: {error}"
            );
        }
        // Outside extensions, too: `cue export` of the package fails.
        assert!(
            evaluate(one("package tartan\nnote: string\n"))
                .await
                .is_err()
        );
        // Defaults, open lists and optional fields are concrete.
        let config = evaluate(one(&entry("{x: int | *3, y: [...string], z?: string}")))
            .await
            .expect("valid");
        assert_eq!(
            config.extensions["kanban.tartan.rawkode.academy"].settings,
            json!({"x": 3, "y": []})
        );
    }

    #[tokio::test]
    async fn adds_no_files_to_the_evaluation() {
        // A module that declares no dependencies cannot import one: nothing is added to it.
        let unresolved = one(
            "package tartan\n\nimport \"tartan.test/nowhere/issues\"\n\nextensions: \"issues.tartan.rawkode.academy\": issues.#Extension\n",
        );
        assert!(evaluate(unresolved).await.is_err());
        // A root file named like an injected schema file is evaluated as written.
        let config = evaluate(files(&[
            ("tartan.cue", "package tartan\n"),
            (
                "zz_tartan_schema.cue",
                "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"1.0.0\"\n",
            ),
        ]))
        .await
        .expect("valid");
        assert_eq!(
            config.extensions["issues.tartan.rawkode.academy"].version,
            "1.0.0"
        );
        // Without a module the package is refused: the forge supplies no module of its own.
        let outside = ConfigFiles::from_iter([(
            "tartan.cue".to_owned(),
            "package tartan\nextensions: \"issues.tartan.rawkode.academy\": version: \"1.0.0\"\n"
                .to_owned(),
        )]);
        let error = evaluate(outside).await.expect_err("no module").to_string();
        assert!(error.contains("cue.mod/module.cue"), "{error}");
    }

    #[test]
    fn registry_failures_are_transient_and_answers_are_not() {
        assert!(
            classify("dial tcp 127.0.0.1:8080: connect: connection refused".into()).is_transient()
        );
        assert!(classify("503 Service Unavailable: UNAVAILABLE".into()).is_transient());
        assert!(
            !classify("404 Not Found: module example.com/x@v0.1.0 not found".into()).is_transient()
        );
        assert!(!classify("conflicting values 1 and 2".into()).is_transient());
    }

    #[tokio::test]
    async fn privacy_is_opt_in() {
        assert!(!check(json!({})).expect("empty").private);
        assert!(!check(json!({"private": false})).expect("public").private);
        let config = evaluate(one("package tartan\nprivate: true\n"))
            .await
            .expect("private");
        assert!(config.private);
        assert!(check(json!({"private": "true"})).is_err());
    }

    #[test]
    fn checks_the_exported_shape() {
        let config = check(json!({
            "extensions": {"issues.tartan.rawkode.academy": {"id": "issues.tartan.rawkode.academy", "version": "0.6.0"}},
        }))
        .expect("valid");
        assert_eq!(
            config.extensions["issues.tartan.rawkode.academy"].settings,
            json!({})
        );
        // Closed top-level schema rejects unknown keys / typos with or without `extensions`.
        let typo = check(json!({"extensons": {}})).expect_err("unknown top-level key");
        assert!(typo.to_string().contains("extensons"), "{typo}");
        let extra = check(json!({
            "extensions": {"issues.tartan.rawkode.academy": {"version": "0.6.0"}},
            "helpers": {"anything": true},
        }))
        .expect_err("closed schema rejects top-level helpers");
        assert!(extra.to_string().contains("helpers"), "{extra}");
        assert!(check(json!([])).is_err());
        assert!(check(json!({"extensions": {"a": {"version": null}}})).is_err());
        assert!(check(json!({"helpers": [1, null]})).is_err());
        assert!(check(json!({"extensions": {"a": {"version": "1.0.0+build.1"}}})).is_ok());
    }

    #[test]
    fn write_rejects_traversal_and_absolute_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        for bad in [
            "",
            "/etc/passwd",
            "../escape.cue",
            "a/../b.cue",
            "./a.cue",
            "a\\b.cue",
        ] {
            assert!(
                write(dir.path(), bad, "package tartan\n").is_err(),
                "{bad:?}"
            );
        }
        write(dir.path(), "sub/tartan.cue", "package tartan\n").expect("valid relative path");
        assert!(dir.path().join("sub/tartan.cue").is_file());
    }

    #[test]
    fn evaluate_dir_enforces_timeout() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "cue.mod/module.cue", MODULE).expect("module");
        write(dir.path(), "tartan.cue", "package tartan\nprivate: true\n").expect("cue");
        // A zero timeout reliably triggers the timeout guard.
        let err = evaluate_dir_with_timeout(dir.path(), PACKAGE, Duration::ZERO)
            .expect_err("zero timeout must fail");
        assert!(err.contains("timed out"), "{err}");
    }

    #[test]
    fn checks_signing_without_extensions() {
        let rule = json!({"require": [{"refs": ["refs/heads/main"], "signers": ["did:plc:abcdefghijklmnopqrstuvwx"]}]});
        let config = check(json!({"signing": rule})).expect("valid");
        assert!(config.extensions.is_empty());
        let signing = config.signing.expect("a rule");
        assert!(signing.coverage("refs/heads/main").is_covered());
        let typo = check(json!({"signing": {"requires": []}})).expect_err("a typo");
        assert!(typo.to_string().contains("signing.requires"), "{typo}");
        let with_extensions = check(json!({
            "signing": {"require": [{"refs": ["refs/heads/main"]}]},
            "extensions": {"issues.tartan.rawkode.academy": {"version": "0.6.0"}},
        }))
        .expect("valid");
        assert!(with_extensions.signing.is_some());
        assert_eq!(with_extensions.extensions.len(), 1);
        assert!(
            check(json!({"extensions": {}}))
                .expect("valid")
                .signing
                .is_none()
        );
    }

    #[test]
    fn a_mirrors_key_is_pointed_at_the_extension() {
        let mirrors = json!({"mirrors": {"github": {"url": "git@github.com:acme/web.git"}}});
        let error = check(mirrors).expect_err("no such setting").to_string();
        assert!(error.contains("mirrors.tartan.rawkode.academy"), "{error}");
    }

    #[tokio::test]
    async fn inventory_is_a_closed_exported_root_setting() {
        let config = evaluate(one(r#"package tartan
inventory: {
  groups: ["work"]
  repositories: ["work/forge"]
  placements: "group/work": "dedicated"
  subscribers: audit: "repo.>"
}
"#))
        .await
        .expect("inventory");
        let inventory = config.inventory.expect("declared");
        assert_eq!(inventory.groups, ["work"]);
        assert_eq!(inventory.repositories, ["work/forge"]);
        assert_eq!(inventory.placements["group/work"], "dedicated");
        assert_eq!(inventory.subscribers["audit"], "repo.>");
        for value in [
            json!({"repositories": "work/forge"}),
            json!({"delete": ["work"]}),
            json!({"ci_paused": true}),
        ] {
            assert!(check(json!({"inventory":value})).is_err());
        }
    }

    #[tokio::test]
    async fn evaluates_a_root_with_signing_but_no_extensions() {
        let config = evaluate(one(
            "package tartan\nsigning: require: [{refs: [\"refs/heads/main\", \"refs/tags/**\"], signers: [\"did:plc:abcdefghijklmnopqrstuvwx\"]}]\n",
        ))
        .await
        .expect("valid");
        assert!(config.extensions.is_empty());
        assert!(
            config
                .signing
                .expect("a rule")
                .coverage("refs/tags/v1")
                .is_covered()
        );
        let typo = evaluate(one("package tartan\nsigning: requires: []\n"))
            .await
            .expect_err("a typo");
        assert!(typo.to_string().contains("signing.requires"), "{typo}");
    }
}
