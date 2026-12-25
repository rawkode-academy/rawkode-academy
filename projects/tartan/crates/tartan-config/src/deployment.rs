//! The deployment's configuration: the CUE package `forge` in the file or directory named by
//! `TARTAN_CONFIG`, usually mounted from the deployment's config map.
//!
//! ```cue
//! package forge
//!
//! sources: "tartan.rawkode.academy": "ghcr.io/rawkode/cue"
//! modules: [
//!     "tartan.rawkode.academy/types@v0.1.0",
//!     "tartan.rawkode.academy/issues@v0.6.0",
//! ]
//! auth: oidc: google: {
//!     issuer:    "https://accounts.google.com"
//!     client_id: "1234.apps.googleusercontent.com"
//! }
//! owners: ["google:sub:1029384756"]
//! readers: "owners"
//! participants: "signed_in"
//! ```
//!
//! `modules` lists the CUE module versions the forge makes available, each a fully qualified
//! `path@vX.Y.Z`. `sources` maps module path prefixes to the OCI registries the forge copies
//! them from, written as `CUE_REGISTRY` writes a registry: `host[:port][/repository-prefix]`,
//! optionally with `+insecure` (plain HTTP) or `+secure`. A module comes from the source with
//! the longest prefix that matches whole path elements of its path.
//!
//! `auth: oidc` lists the OpenID Connect providers people sign in with, by provider id
//! ([`OidcProvider`]); each provider's client secret comes from the environment, never from this
//! file. `owners` lists the forge's administrators as identity references ([`IdentityRef`]): at
//! least one, each distinct, each naming a configured provider or a DID. `readers` says who else
//! may read: `"owners"` (the default when it is absent: nobody else), `"signed_in"` (anyone who
//! signs in) or a list of distinct identity references. `participants` says, in the same form,
//! who else may participate: read, and call the tools and actions extensions declare
//! `participate`, such as opening an issue or commenting (default `"owners"`: nobody else). All
//! three change only when the forge restarts with a new configuration.
//!
//! `mirrors: known_hosts` lists SSH host keys, as `known_hosts` lines, that extensions such as
//! Mirrors may push to besides the public forges', which the forge knows.
//!
//! The forge evaluates the operator's deployment package locally, without a registry.
//! It can import only CUE's standard library. If the file or directory has no
//! `cue.mod/module.cue`, the evaluator supplies a temporary empty module. This leaves
//! the result of `cue export` unchanged.
//!
//! A configuration that does not evaluate,
//! has a key other than `modules`, `sources`, `auth`, `owners`, `readers`, `participants`,
//! `inventory_repository`, `mirrors`, `secrets`, `file_signing`, `telemetry`, `refused_crawlers` and `ci`, lists a module that
//! is not fully qualified or names no source for it, lists no owner, or lists an invalid or
//! repeated identity reference, or one naming a provider it does not configure, is refused, and
//! the forge does not start.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

pub use crate::ci_deployment::{
    CiBackendConfig, CiDeploymentConfig, DEFAULT_CI_DEADLINE_SECS, DEFAULT_CI_MAX_CONCURRENT,
    DEFAULT_FLY_OIDC_SOCKET, DEFAULT_NAMESPACE_OIDC_AUDIENCE, MAX_CI_DEADLINE_SECS,
    MAX_SELF_ISSUER_TTL_SECS, MIN_CI_DEADLINE_SECS, NamespaceAuthConfig, NamespaceBackendConfig,
    OidcHttpMethod, OidcTokenProviderConfig, RunnerPlacement,
};
pub use crate::did::Did;
pub use crate::identity_ref::IdentityRef;
use crate::identity_ref::is_provider_id;
use crate::secret_backends::CloudSecretBackend;
pub use crate::telemetry::TelemetryAuthConfig;

/// The CUE package a deployment's configuration is.
pub const PACKAGE: &str = "forge";

/// A deployment's configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deployment {
    /// The immutable ID of the single repository authorized to administer the forge tree.
    /// Grant this only to an owner-controlled repository. Disabled when absent.
    pub inventory_repository: Option<String>,
    /// The module versions the forge makes available, in the order listed.
    pub modules: Vec<ModuleVersion>,
    /// The registries modules are copied from, by module path prefix.
    pub sources: BTreeMap<String, Source>,
    /// The OpenID Connect providers people sign in with, by provider id.
    pub oidc: BTreeMap<String, OidcProvider>,
    /// The forge's administrators, in the order listed; [`parse`] refuses an empty list.
    pub owners: Vec<IdentityRef>,
    /// Who other than the owners may read.
    pub readers: Readers,
    /// Who other than the owners may participate (and so also read).
    pub participants: Readers,
    /// Optional native CI deployment settings (`ci:` block).
    pub ci: Option<CiDeploymentConfig>,
    /// SSH host keys, as `known_hosts` lines, extensions may push to besides the public forges'.
    pub mirror_known_hosts: Vec<String>,
    /// Where the forge keeps the secrets it makes (`secrets:`): a cloud backend, or `None` for
    /// the forge's own object store (`kind: "local"`, the default).
    pub secrets: Option<CloudSecretBackend>,
    /// Installation keys for extension files, managed outside the forge.
    pub file_signing: Option<crate::file_signing::SigningConfig>,
    /// How the forge signs in to its OpenTelemetry collector (`telemetry:`), if it has to.
    pub telemetry: Option<TelemetryAuthConfig>,
    /// Crawlers that ignore `robots.txt` (`refused_crawlers:`), by a part of their user agent:
    /// they get a 403 for the pages it disallows.
    pub refused_crawlers: Vec<String>,
}

/// An OpenID Connect provider people sign in with (`auth: oidc: <id>: {…}`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OidcProvider {
    /// The issuer: its discovery document is `<issuer>/.well-known/openid-configuration`.
    pub issuer: String,
    /// The forge's client id at the provider.
    pub client_id: String,
    /// The name the sign-in page shows; the provider id when not set.
    pub name: String,
    /// The scopes asked for; always includes `openid`.
    pub scopes: Vec<String>,
    /// Whether the forge is a public client of the provider (`public: true`): it proves the
    /// code exchange with PKCE alone and has no client secret.
    pub public: bool,
    /// Whether its `preferred_username` names one person at a time (`usernames: true`), so that
    /// configuration can name people by it ([`IdentityRef::Username`]). At most one provider.
    pub usernames: bool,
}

/// The scopes asked for when a provider lists none.
pub const DEFAULT_OIDC_SCOPES: [&str; 3] = ["openid", "email", "profile"];

/// The environment variable that holds provider `id`'s client secret:
/// `TARTAN_OIDC_<ID>_CLIENT_SECRET`, the id upper-cased with `-` written `_`.
pub fn oidc_secret_variable(id: &str) -> String {
    format!(
        "TARTAN_OIDC_{}_CLIENT_SECRET",
        id.to_uppercase().replace('-', "_")
    )
}

/// Who other than the forge's owners may read, or participate (`participants` uses the same
/// form).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Readers {
    /// Nobody else: other people who sign in see that the forge is private (`"owners"`).
    #[default]
    Owners,
    /// Anyone who signs in (`"signed_in"`).
    SignedIn,
    /// The people these identity references name, in the order listed.
    Listed(Vec<IdentityRef>),
}

impl Readers {
    /// Whether an account with these canonical references may read under this setting, owners
    /// aside.
    pub fn admits<S: AsRef<str>>(&self, references: &[S]) -> bool {
        match self {
            Self::Owners => false,
            Self::SignedIn => true,
            Self::Listed(listed) => matches_any(listed, references),
        }
    }
}

/// Whether any of `references` (canonical, as an account's are) is one of `listed`.
pub fn matches_any<S: AsRef<str>>(listed: &[IdentityRef], references: &[S]) -> bool {
    listed.iter().any(|entry| {
        let canonical = entry.canonical();
        references
            .iter()
            .any(|reference| reference.as_ref() == canonical)
    })
}

/// One version of a CUE module, such as `tartan.rawkode.academy/issues@v0.6.0`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleVersion {
    /// The module path, without a major version suffix: `tartan.rawkode.academy/issues`.
    pub path: String,
    /// The version, with its leading `v`: `v0.6.0`.
    pub version: String,
}

/// An OCI registry modules are copied from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The registry's host, with its port if it has one.
    pub host: String,
    /// The repository prefix the module path is appended to; empty for none.
    pub prefix: String,
    /// Whether the registry is reached over plain HTTP.
    pub insecure: bool,
}

/// Why a deployment's configuration was refused.
#[derive(Debug, thiserror::Error)]
pub enum DeploymentError {
    /// The configuration could not be read.
    #[error("{path}: {message}")]
    Read {
        /// The path that was read.
        path: String,
        /// Why it failed.
        message: String,
    },
    /// The CUE does not evaluate.
    #[error("the package {PACKAGE} does not evaluate: {0}")]
    Evaluation(String),
    /// The value has the wrong shape, or an entry is invalid.
    #[error("{0}")]
    Invalid(String),
}

static MODULE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    // The first element is a domain name; every element is lower case, as OCI repository names
    // and CUE module paths both require.
    Regex::new(r"^[a-z0-9]+([.-][a-z0-9]+)*\.[a-z]{2,}(/[a-z0-9]+([._-][a-z0-9]+)*)*$")
        .expect("valid regex")
});
static MODULE_VERSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z.-]+)?$")
        .expect("valid regex")
});
static CRAWLER_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[a-z0-9_-]*(bot|crawl|spider|agent)[a-z0-9_-]*$").expect("valid regex")
});
static PATH_PREFIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9]+([.-][a-z0-9]+)*(/[a-z0-9]+([._-][a-z0-9]+)*)*$").expect("valid regex")
});
static HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^([a-zA-Z0-9]([a-zA-Z0-9.-]*[a-zA-Z0-9])?|\[[0-9a-fA-F:]+\])(:[0-9]{1,5})?$")
        .expect("valid regex")
});

fn valid_registry_host(host: &str) -> bool {
    if !HOST.is_match(host) {
        return false;
    }
    if let Some((base, port)) = host.rsplit_once(':')
        && !base.is_empty()
        && !host.ends_with(']')
    {
        return crate::ci_deployment::valid_port_str(port);
    }
    true
}

impl ModuleVersion {
    /// The module's major version: `v0` for `v0.6.0`.
    pub fn major(&self) -> &str {
        self.version
            .split_once('.')
            .map_or(self.version.as_str(), |(major, _)| major)
    }
}

impl std::fmt::Display for ModuleVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}@{}", self.path, self.version)
    }
}

impl std::str::FromStr for ModuleVersion {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let Some((path, version)) = text.split_once('@') else {
            return Err(format!("{text:?} has no version: write path@vX.Y.Z"));
        };
        if !MODULE_PATH.is_match(path) {
            return Err(format!(
                "{text:?} does not name a fully qualified module path"
            ));
        }
        if !MODULE_VERSION.is_match(version) {
            return Err(format!(
                "{text:?} does not name a version such as v1.2.0 (a major version alone is not one)"
            ));
        }
        Ok(Self {
            path: path.to_owned(),
            version: version.to_owned(),
        })
    }
}

impl std::str::FromStr for Source {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (location, security) = match text.rsplit_once('+') {
            Some((location, "insecure")) => (location, Some(true)),
            Some((location, "secure")) => (location, Some(false)),
            Some(_) => return Err(format!("{text:?}: only +insecure or +secure may follow")),
            None => (text, None),
        };
        let (host, prefix) = location.split_once('/').unwrap_or((location, ""));
        if !valid_registry_host(host) {
            return Err(format!(
                "{text:?} does not start with a valid registry host"
            ));
        }
        if !prefix.is_empty() && !PATH_PREFIX.is_match(prefix) {
            return Err(format!("{text:?} has an invalid repository prefix"));
        }
        // As with CUE_REGISTRY, a registry on the local machine defaults to plain HTTP.
        let local = ["localhost", "127.0.0.1", "[::1]"]
            .iter()
            .any(|name| host == *name || host.starts_with(&format!("{name}:")));
        Ok(Self {
            host: host.to_owned(),
            prefix: prefix.to_owned(),
            insecure: security.unwrap_or(local),
        })
    }
}

impl Source {
    /// The repository a module is in at this source.
    pub fn repository(&self, module_path: &str) -> String {
        if self.prefix.is_empty() {
            module_path.to_owned()
        } else {
            format!("{}/{module_path}", self.prefix)
        }
    }
}

impl Deployment {
    /// Whether an account with these canonical references is one of the forge's owners.
    pub fn is_owner<S: AsRef<str>>(&self, references: &[S]) -> bool {
        matches_any(&self.owners, references)
    }

    /// The source a module path is copied from: the one whose prefix matches the most whole
    /// path elements.
    pub fn source_for(&self, module_path: &str) -> Option<&Source> {
        self.sources
            .iter()
            .filter(|(prefix, _)| {
                module_path == prefix.as_str()
                    || module_path
                        .strip_prefix(prefix.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|(prefix, _)| prefix.len())
            .map(|(_, source)| source)
    }
}

/// Reads the deployment configuration at `path`: a CUE file, or a directory holding the
/// package `forge` (as a module when it has `cue.mod/module.cue`).
pub fn load(path: &Path) -> Result<Deployment, DeploymentError> {
    let read_error = |message: String| DeploymentError::Read {
        path: path.display().to_string(),
        message,
    };
    let metadata = std::fs::metadata(path).map_err(|error| read_error(error.to_string()))?;
    let value = if metadata.is_dir() {
        evaluate_directory(path)
    } else {
        // A single file is evaluated on its own, as `cue export <file>` would.
        let dir = tempfile::tempdir().map_err(|error| read_error(error.to_string()))?;
        let name = path
            .file_name()
            .ok_or_else(|| read_error("no file name".into()))?;
        std::fs::copy(path, dir.path().join(name)).map_err(|e| read_error(e.to_string()))?;
        evaluate_directory(dir.path())
    };
    parse(value.map_err(DeploymentError::Evaluation)?)
}

/// The module a deployment configuration without its own module is evaluated in: it declares
/// no dependencies and holds no package to import, so only the standard library can be
/// imported, as outside any module. Its language version matches [`crate::LANGUAGE_VERSION`].
const OUTSIDE_MODULE: &str =
    "module: \"tartan.invalid/outside-any-module\"\nlanguage: version: \"v0.18.0\"\n";

/// The subdirectory of [`OUTSIDE_MODULE`] that holds the configuration's files.
const OUTSIDE_DIR: &str = "files";

/// Evaluates the package `forge` in `dir`: in place when `dir` is a module, otherwise its root
/// `*.cue` files in [`OUTSIDE_MODULE`].
fn evaluate_directory(dir: &Path) -> Result<Value, String> {
    if dir.join("cue.mod/module.cue").is_file() {
        return crate::evaluate_module_package(dir, PACKAGE);
    }
    let outside = tempfile::tempdir().map_err(|error| error.to_string())?;
    let files = outside.path().join(OUTSIDE_DIR);
    std::fs::create_dir_all(outside.path().join("cue.mod")).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&files).map_err(|e| e.to_string())?;
    std::fs::write(outside.path().join("cue.mod/module.cue"), OUTSIDE_MODULE)
        .map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let is_cue = Path::new(&name).extension().is_some_and(|ext| ext == "cue");
        // Metadata follows symbolic links, as config map mounts use them.
        if is_cue && std::fs::metadata(entry.path()).is_ok_and(|m| m.is_file()) {
            std::fs::copy(entry.path(), files.join(&name)).map_err(|e| e.to_string())?;
        }
    }
    crate::evaluate_module_package(&files, PACKAGE)
}

/// Reads an exported deployment configuration.
pub fn parse(value: Value) -> Result<Deployment, DeploymentError> {
    let invalid = |message: String| Err(DeploymentError::Invalid(message));
    if let Some(path) = crate::first_null(&value) {
        return invalid(format!("{path} is not concrete or is null"));
    }
    let Value::Object(mut root) = value else {
        return invalid(format!("the package {PACKAGE} is not a struct"));
    };
    let mut deployment = Deployment::default();
    if let Some(value) = root.remove("inventory_repository") {
        let Value::String(id) = value else {
            return invalid("inventory_repository must be a repository ID".into());
        };
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return invalid(
                "inventory_repository must be an immutable repository ID, without a path or URL"
                    .into(),
            );
        }
        deployment.inventory_repository = Some(id);
    }
    match root.remove("sources") {
        None => {}
        Some(Value::Object(sources)) => {
            for (prefix, source) in sources {
                if !PATH_PREFIX.is_match(&prefix) {
                    return invalid(format!("sources: {prefix:?} is not a module path prefix"));
                }
                let Value::String(source) = source else {
                    return invalid(format!("sources.{prefix:?} is {source}, not a string"));
                };
                let source = source
                    .parse()
                    .map_err(|e| DeploymentError::Invalid(format!("sources.{prefix:?}: {e}")))?;
                deployment.sources.insert(prefix, source);
            }
        }
        Some(other) => return invalid(format!("sources is {other}, not a struct")),
    }
    match root.remove("modules") {
        None => {}
        Some(Value::Array(modules)) => {
            for module in modules {
                let Value::String(module) = module else {
                    return invalid(format!("modules: {module} is not a string"));
                };
                let module: ModuleVersion = module
                    .parse()
                    .map_err(|e| DeploymentError::Invalid(format!("modules: {e}")))?;
                if deployment.source_for(&module.path).is_none() {
                    return invalid(format!("modules: no source serves {module}"));
                }
                if deployment.modules.contains(&module) {
                    return invalid(format!("modules: {module} is listed twice"));
                }
                deployment.modules.push(module);
            }
        }
        Some(other) => return invalid(format!("modules is {other}, not a list")),
    }
    match root.remove("auth") {
        None => {}
        Some(Value::Object(mut auth)) => {
            match auth.remove("oidc") {
                None => {}
                Some(Value::Object(providers)) => {
                    for (id, provider) in providers {
                        let provider = oidc_provider(&id, provider)?;
                        deployment.oidc.insert(id, provider);
                    }
                    if deployment.oidc.values().filter(|p| p.usernames).count() > 1 {
                        return invalid("auth.oidc: only one provider can have usernames".into());
                    }
                }
                Some(other) => return invalid(format!("auth.oidc is {other}, not a struct")),
            }
            if let Some(key) = auth.keys().next() {
                return invalid(format!("auth.{key} is not a setting: auth has oidc"));
            }
        }
        Some(other) => return invalid(format!("auth is {other}, not a struct")),
    }
    deployment.owners = match root.remove("owners") {
        None => return invalid(no_owners()),
        Some(Value::Array(owners)) if owners.is_empty() => return invalid(no_owners()),
        Some(Value::Array(owners)) => references(&deployment, "owners", owners)?,
        Some(other) => {
            return invalid(format!(
                "owners is {other}, not a list of identity references"
            ));
        }
    };
    deployment.readers = match root.remove("readers") {
        None => Readers::Owners,
        Some(Value::String(mode)) if mode == "owners" => Readers::Owners,
        Some(Value::String(mode)) if mode == "signed_in" => Readers::SignedIn,
        Some(Value::Array(readers)) => {
            Readers::Listed(references(&deployment, "readers", readers)?)
        }
        Some(other) => {
            return invalid(format!(
                "readers is {other}: it is \"owners\" (the default), \"signed_in\" or a list of identity references"
            ));
        }
    };
    deployment.participants = match root.remove("participants") {
        None => Readers::Owners,
        Some(Value::String(mode)) if mode == "owners" => Readers::Owners,
        Some(Value::String(mode)) if mode == "signed_in" => Readers::SignedIn,
        Some(Value::Array(participants)) => {
            Readers::Listed(references(&deployment, "participants", participants)?)
        }
        Some(other) => {
            return invalid(format!(
                "participants is {other}: it is \"owners\" (the default), \"signed_in\" or a list of identity references"
            ));
        }
    };
    match root.remove("mirrors") {
        None => {}
        Some(Value::Object(mut mirrors)) => {
            match mirrors.remove("known_hosts") {
                None => {}
                Some(Value::Array(lines)) => {
                    for line in lines {
                        match line {
                            Value::String(line) if valid_known_host(&line) => {
                                deployment.mirror_known_hosts.push(line);
                            }
                            other => {
                                return invalid(format!(
                                    "mirrors.known_hosts: {other} is not a known_hosts line such as \"git.example.com ssh-ed25519 AAAA…\""
                                ));
                            }
                        }
                    }
                }
                Some(other) => {
                    return invalid(format!("mirrors.known_hosts is {other}, not a list"));
                }
            }
            if let Some(key) = mirrors.keys().next() {
                return invalid(format!(
                    "mirrors.{key} is not a setting: mirrors has known_hosts"
                ));
            }
        }
        Some(other) => return invalid(format!("mirrors is {other}, not a struct")),
    }
    deployment.secrets = match root.remove("secrets") {
        None => None,
        Some(secrets) => crate::secret_backends::parse_secrets(secrets)?,
    };
    deployment.file_signing = root
        .remove("file_signing")
        .map(crate::file_signing::parse_signing)
        .transpose()?;
    deployment.telemetry = root
        .remove("telemetry")
        .map(crate::telemetry::parse_telemetry)
        .transpose()?;
    if let Some(crawlers) = root.remove("refused_crawlers") {
        deployment.refused_crawlers = parse_refused_crawlers(crawlers)?;
    }
    deployment.ci = match root.remove("ci") {
        None => None,
        Some(ci) => Some(crate::ci_deployment::parse_ci(ci)?),
    };
    if let Some(key) = root.keys().next() {
        return invalid(format!(
            "{key:?} is not a setting: the package {PACKAGE} has modules, sources, auth, owners, readers, participants, inventory_repository, mirrors, secrets, file_signing, telemetry, refused_crawlers and ci"
        ));
    }
    Ok(deployment)
}

/// The product names `refused_crawlers` lists. A name is matched anywhere in a user agent, so one
/// that browsers or Git send too would lock people out.
fn parse_refused_crawlers(value: Value) -> Result<Vec<String>, DeploymentError> {
    let invalid = |message: String| Err(DeploymentError::Invalid(message));
    let Value::Array(names) = value else {
        return invalid(format!("refused_crawlers is {value}, not a list"));
    };
    let mut crawlers = Vec::with_capacity(names.len());
    for name in names {
        match name {
            Value::String(name) if CRAWLER_NAME.is_match(&name) => crawlers.push(name),
            other => {
                return invalid(format!(
                    "refused_crawlers: {other} is not a crawler's product name such as \"ExampleBot\": letters, digits, - and _, with \"bot\", \"crawl\", \"spider\" or \"agent\" in it"
                ));
            }
        }
    }
    Ok(crawlers)
}

/// Whether `line` is a `known_hosts` line: hosts, a key type and a base64 key, on one line.
fn valid_known_host(line: &str) -> bool {
    let parts: Vec<&str> = line.split_whitespace().collect();
    !line.contains(['\n', '\r'])
        && parts.len() >= 3
        && !parts[0].starts_with('#')
        && (parts[1].starts_with("ssh-")
            || parts[1].starts_with("ecdsa-")
            || matches!(
                parts[1],
                "sk-ssh-ed25519@openssh.com" | "sk-ecdsa-sha2-nistp256@openssh.com"
            ))
        && !parts[2].is_empty()
        && parts[2]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

fn no_owners() -> String {
    "owners must list at least one identity reference: the forge's administrators, such as \
     \"<provider>:sub:<subject>\", \"<provider>:email:<address>\" or a DID"
        .into()
}

/// Reads provider `id` of `auth.oidc`.
fn oidc_provider(id: &str, value: Value) -> Result<OidcProvider, DeploymentError> {
    let invalid = |message: String| {
        Err(DeploymentError::Invalid(format!(
            "auth.oidc.{id}: {message}"
        )))
    };
    if !is_provider_id(id) {
        return invalid(
            "a provider id starts with a-z, has only a-z, 0-9 and -, is at most 32 characters and is not did"
                .into(),
        );
    }
    let Value::Object(mut fields) = value else {
        return invalid(format!("{value} is not a struct"));
    };
    let mut text = |name: &str, required: bool| -> Result<Option<String>, DeploymentError> {
        match fields.remove(name) {
            None if required => Err(DeploymentError::Invalid(format!(
                "auth.oidc.{id}: {name} is required"
            ))),
            None => Ok(None),
            Some(Value::String(text)) if !text.trim().is_empty() => Ok(Some(text)),
            Some(other) => Err(DeploymentError::Invalid(format!(
                "auth.oidc.{id}: {name} is {other}, not a non-empty string"
            ))),
        }
    };
    let issuer = text("issuer", true)?.unwrap_or_default();
    let client_id = text("client_id", true)?.unwrap_or_default();
    let name = text("name", false)?.unwrap_or_else(|| id.to_owned());
    let (scheme, rest) = issuer.split_once("://").unwrap_or(("", ""));
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !host.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => host,
        _ => authority,
    };
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if host.is_empty() || authority.contains('@') {
        return invalid(format!("issuer {issuer:?} is not an https URL"));
    }
    if scheme != "https" && !(scheme == "http" && loopback) {
        return invalid(format!(
            "issuer {issuer:?} is not https (plain http is accepted only for a loopback host)"
        ));
    }
    if issuer.contains(['?', '#']) || issuer.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return invalid(format!(
            "issuer {issuer:?} has a query, a fragment or spaces"
        ));
    }
    let scopes = match fields.remove("scopes") {
        None => DEFAULT_OIDC_SCOPES
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        Some(Value::Array(scopes)) => {
            let mut list = Vec::with_capacity(scopes.len());
            for scope in scopes {
                match scope {
                    Value::String(scope)
                        if !scope.is_empty()
                            && scope
                                .chars()
                                .all(|c| c.is_ascii_graphic() && c != '"' && c != '\\') =>
                    {
                        if !list.contains(&scope) {
                            list.push(scope);
                        }
                    }
                    other => return invalid(format!("scopes: {other} is not a scope")),
                }
            }
            if !list.iter().any(|scope| scope == "openid") {
                list.insert(0, "openid".to_owned());
            }
            list
        }
        Some(other) => return invalid(format!("scopes is {other}, not a list")),
    };
    let mut flag = |name: &str| match fields.remove(name) {
        None => Ok(false),
        Some(Value::Bool(flag)) => Ok(flag),
        Some(other) => Err(DeploymentError::Invalid(format!(
            "auth.oidc.{id}: {name} is {other}, not true or false"
        ))),
    };
    let public = flag("public")?;
    let usernames = flag("usernames")?;
    if let Some(key) = fields.keys().next() {
        return invalid(format!(
            "{key} is not a setting: a provider has issuer, client_id, name, scopes, public and usernames (its secret is {})",
            oidc_secret_variable(id)
        ));
    }
    Ok(OidcProvider {
        issuer,
        client_id,
        name,
        scopes,
        public,
        usernames,
    })
}

/// Reads a list of distinct identity references, naming `setting` and the entry in any error.
fn references(
    deployment: &Deployment,
    setting: &str,
    values: Vec<Value>,
) -> Result<Vec<IdentityRef>, DeploymentError> {
    let mut references: Vec<IdentityRef> = Vec::with_capacity(values.len());
    for (index, value) in values.into_iter().enumerate() {
        let Value::String(text) = value else {
            return Err(DeploymentError::Invalid(format!(
                "{setting}[{index}] is {value}, not an identity reference"
            )));
        };
        let reference: IdentityRef = text
            .parse()
            .map_err(|e| DeploymentError::Invalid(format!("{setting}[{index}]: {e}")))?;
        if let Some(provider) = reference.provider()
            && !deployment.oidc.contains_key(provider)
        {
            return Err(DeploymentError::Invalid(format!(
                "{setting}[{index}]: {reference} names the provider {provider:?}, which auth.oidc does not list"
            )));
        }
        if matches!(reference, IdentityRef::Username(_))
            && !deployment.oidc.values().any(|provider| provider.usernames)
        {
            return Err(DeploymentError::Invalid(format!(
                "{setting}[{index}]: {reference} is a username, and no provider in auth.oidc has usernames: true"
            )));
        }
        if references.contains(&reference) {
            return Err(DeploymentError::Invalid(format!(
                "{setting}[{index}]: {reference} is listed twice"
            )));
        }
        references.push(reference);
    }
    Ok(references)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn write(dir: &Path, name: &str, contents: &str) {
        std::fs::write(dir.join(name), contents).expect("write");
    }

    #[test]
    fn loads_a_directory_and_a_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        write(
            dir.path(),
            "forge.cue",
            r#"package forge

let issues = "tartan.rawkode.academy/issues"

sources: {
	"github.com/rawkode":     "ghcr.io/rawkode/cue"
	"tartan.rawkode.academy": "localhost:5000"
	(issues):                 "registry.example.com:8443/mirror+insecure"
}
modules: [
	"tartan.rawkode.academy/types@v0.1.0",
	"\(issues)@v0.6.0",
	"github.com/rawkode/other@v1.2.3-rc.1",
]
auth: oidc: google: {
	issuer:    "https://accounts.google.com"
	client_id: "1234.apps.googleusercontent.com"
	name:      "Google"
}
owners: ["did:web:rawkode.dev", "google:email:Ada@Example.com", "google:sub:1029"]
"#,
        );
        write(dir.path(), "notes.txt", "not CUE\n");
        let deployment = load(dir.path()).expect("valid");
        assert_eq!(
            deployment
                .modules
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec![
                "tartan.rawkode.academy/types@v0.1.0",
                "tartan.rawkode.academy/issues@v0.6.0",
                "github.com/rawkode/other@v1.2.3-rc.1",
            ]
        );
        let issues = deployment
            .source_for("tartan.rawkode.academy/issues")
            .expect("a source");
        assert_eq!(
            issues,
            &Source {
                host: "registry.example.com:8443".into(),
                prefix: "mirror".into(),
                insecure: true,
            }
        );
        assert_eq!(
            issues.repository("tartan.rawkode.academy/issues"),
            "mirror/tartan.rawkode.academy/issues"
        );
        let other = deployment
            .source_for("github.com/rawkode/other")
            .expect("a source");
        assert_eq!(
            (other.host.as_str(), other.prefix.as_str(), other.insecure),
            ("ghcr.io", "rawkode/cue", false)
        );
        let types = deployment
            .source_for("tartan.rawkode.academy/types")
            .expect("a source");
        assert!(types.insecure, "localhost defaults to plain HTTP");
        assert_eq!(deployment.modules[1].major(), "v0");
        assert_eq!(
            deployment
                .owners
                .iter()
                .map(IdentityRef::canonical)
                .collect::<Vec<_>>(),
            vec![
                "did:web:rawkode.dev",
                "google:email:ada@example.com",
                "google:sub:1029"
            ]
        );
        assert!(deployment.is_owner(&["did:web:rawkode.dev"]));
        assert!(deployment.is_owner(&["x:sub:1", "google:email:ada@example.com"]));
        assert!(!deployment.is_owner(&["did:web:example.com", "google:sub:1030"]));
        assert_eq!(
            deployment.oidc["google"],
            OidcProvider {
                issuer: "https://accounts.google.com".into(),
                client_id: "1234.apps.googleusercontent.com".into(),
                name: "Google".into(),
                scopes: vec!["openid".into(), "email".into(), "profile".into()],
                public: false,
                usernames: false,
            }
        );
        assert_eq!(deployment.readers, Readers::Owners, "the default");

        let file = load(&dir.path().join("forge.cue")).expect("valid");
        assert_eq!(file, deployment);
    }

    const OWNER: &str = "did:plc:abcdefghijklmnopqrstuvwx";

    #[test]
    fn usernames_come_from_one_provider() {
        let provider = |usernames: bool| json!({"issuer": "https://id.example.com", "client_id": "forge", "usernames": usernames});
        let with = |a: bool, b: bool| {
            parse(json!({
                "auth": {"oidc": {"a": provider(a), "b": provider(b)}},
                "owners": ["user:Ada"],
            }))
        };
        let deployment = with(false, true).expect("valid");
        assert!(!deployment.oidc["a"].usernames && deployment.oidc["b"].usernames);
        assert!(deployment.is_owner(&["user:ada"]));
        for (refused, says) in [
            (with(true, true), "only one"),
            (with(false, false), "usernames: true"),
        ] {
            let problem = refused.expect_err("refused").to_string();
            assert!(problem.contains(says), "{problem}");
        }
    }

    #[test]
    fn inventory_source_is_an_optional_deployment_id() {
        let id = "01m9rnqh7xpjn7v7rm8d6a8tsp";
        let config =
            |source: Value| parse(json!({"owners": [OWNER], "inventory_repository":source}));
        assert_eq!(
            config(json!(id))
                .expect("valid")
                .inventory_repository
                .as_deref(),
            Some(id)
        );
        assert!(
            parse(json!({"owners":[OWNER]}))
                .expect("valid")
                .inventory_repository
                .is_none()
        );
        for value in [json!("a/b"), json!(""), json!("x y"), json!(true)] {
            assert!(config(value).is_err());
        }
    }

    #[test]
    fn owners_alone_make_a_configuration() {
        let dir = tempfile::tempdir().expect("temp dir");
        write(
            dir.path(),
            "forge.cue",
            &format!("package forge\nowners: [{OWNER:?}]\n"),
        );
        let deployment = load(dir.path()).expect("valid");
        assert!(deployment.modules.is_empty() && deployment.sources.is_empty());
        assert_eq!(
            deployment.owners,
            vec![IdentityRef::Did(OWNER.parse::<Did>().expect("a DID"))]
        );
        assert_eq!(deployment.readers, Readers::Owners);
    }

    #[test]
    fn refuses_missing_and_invalid_owners() {
        let refused = |value: Value| parse(value).expect_err("refused").to_string();
        let dir = tempfile::tempdir().expect("temp dir");
        write(dir.path(), "forge.cue", "package forge\n");
        assert!(
            load(dir.path())
                .expect_err("no owners")
                .to_string()
                .contains("owners must list at least one identity reference")
        );
        let sources = json!({"github.com/rawkode": "ghcr.io/rawkode"});
        assert!(
            refused(json!({"sources": sources, "modules": []}))
                .contains("owners must list at least one identity reference")
        );
        assert!(
            refused(json!({"owners": []}))
                .contains("owners must list at least one identity reference")
        );
        assert!(refused(json!({"owners": OWNER})).contains("not a list of identity references"));
        assert!(
            refused(json!({"owners": [1]})).contains("owners[0] is 1, not an identity reference")
        );
        let handle = refused(json!({"owners": ["alice.bsky.social"]}));
        assert!(
            handle.contains("owners[0]") && handle.contains("not an identity reference"),
            "{handle}"
        );
        let unknown = refused(json!({"owners": ["google:sub:1"]}));
        assert!(
            unknown.contains("names the provider \"google\", which auth.oidc does not list"),
            "{unknown}"
        );
        let path = refused(json!({"owners": [OWNER, "did:web:example.com:alice"]}));
        assert!(
            path.contains("owners[1]") && path.contains("only hostname-level did:web"),
            "{path}"
        );
        let twice = refused(json!({"owners": [OWNER, "did:web:rawkode.dev", OWNER]}));
        assert!(
            twice.contains(&format!("owners[2]: {OWNER} is listed twice")),
            "{twice}"
        );
        assert!(refused(json!({"owners": ["did:web:example.com%3A443"]})).contains("port"));
        // A localhost DID is syntactically valid; the forge refuses it outside dev-identity.
        let local = parse(json!({"owners": ["did:web:localhost%3A9400"]})).expect("valid");
        assert!(matches!(&local.owners[0], IdentityRef::Did(did) if did.is_localhost()));
    }

    #[test]
    fn reads_who_may_participate() {
        let participants = |value: Value| {
            parse(json!({"owners": [OWNER], "participants": value}))
                .map(|deployment| deployment.participants)
                .map_err(|error| error.to_string())
        };
        assert_eq!(
            parse(json!({"owners": [OWNER]}))
                .expect("valid")
                .participants,
            Readers::Owners,
            "the default: an upgraded forge stays closed"
        );
        assert_eq!(participants(json!("signed_in")), Ok(Readers::SignedIn));
        assert_eq!(
            participants(json!(["did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"])),
            Ok(Readers::Listed(vec![
                "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
                    .parse()
                    .expect("a reference")
            ]))
        );
        let anyone = participants(json!("anyone")).expect_err("refused");
        assert!(anyone.contains("participants is \"anyone\""), "{anyone}");
        let twice = participants(json!(["did:web:rawkode.dev", "did:web:rawkode.dev"]))
            .expect_err("refused");
        assert!(twice.contains("participants[1]"), "{twice}");
    }

    #[test]
    fn reads_who_may_read() {
        let readers = |value: Value| {
            parse(json!({"owners": [OWNER], "readers": value}))
                .map(|deployment| deployment.readers)
                .map_err(|error| error.to_string())
        };
        assert_eq!(readers(json!("owners")), Ok(Readers::Owners));
        assert_eq!(readers(json!("signed_in")), Ok(Readers::SignedIn));
        let listed = readers(json!([
            "did:web:rawkode.dev",
            "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
        ]))
        .expect("valid");
        assert_eq!(
            listed,
            Readers::Listed(vec![
                "did:web:rawkode.dev".parse().expect("a reference"),
                "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
                    .parse()
                    .expect("a reference"),
            ])
        );
        assert!(listed.admits(&["did:web:rawkode.dev"]));
        assert!(!listed.admits(&["did:web:example.com"]));
        assert!(Readers::SignedIn.admits::<&str>(&[]));
        assert!(!Readers::Owners.admits(&[OWNER]));

        let everyone = readers(json!("everyone")).expect_err("refused");
        assert!(
            everyone.contains("readers is \"everyone\"")
                && everyone.contains(
                    "\"owners\" (the default), \"signed_in\" or a list of identity references"
                ),
            "{everyone}"
        );
        assert!(readers(json!(true)).is_err());
        assert!(readers(json!({"did": OWNER})).is_err());
        let twice =
            readers(json!(["did:web:rawkode.dev", "did:web:rawkode.dev"])).expect_err("refused");
        assert!(
            twice.contains("readers[1]: did:web:rawkode.dev is listed twice"),
            "{twice}"
        );
        let invalid = readers(json!(["did:web:rawkode.dev", "bob.test"])).expect_err("refused");
        assert!(
            invalid.contains("readers[1]") && invalid.contains("not an identity reference"),
            "{invalid}"
        );
        assert!(
            readers(json!([2]))
                .expect_err("refused")
                .contains("readers[0] is 2, not an identity reference")
        );
    }

    #[test]
    fn refused_crawlers_are_product_names() {
        let parsed = |crawlers: Value| {
            parse(json!({"owners": [OWNER], "refused_crawlers": crawlers}))
                .map(|deployment| deployment.refused_crawlers)
                .map_err(|error| error.to_string())
        };
        assert_eq!(
            parsed(json!(["ExaSearchBot", "meta-externalagent"])),
            Ok(vec!["ExaSearchBot".into(), "meta-externalagent".into()])
        );
        assert_eq!(parsed(json!([])), Ok(Vec::new()));
        for bad in [json!([""]), json!(["Mozilla"]), json!(["git"]), json!([1])] {
            assert!(
                parsed(bad.clone())
                    .expect_err("refused")
                    .contains("is not a crawler's product name"),
                "{bad}"
            );
        }
        assert!(
            parsed(json!("ExaSearchBot"))
                .expect_err("refused")
                .contains("not a list")
        );
    }

    #[test]
    fn refuses_invalid_configurations() {
        let refused = |value: Value| parse(value).expect_err("refused").to_string();
        let unknown = refused(json!({"owners": [OWNER], "registry": "ghcr.io"}));
        assert!(
            unknown.contains("\"registry\" is not a setting")
                && unknown.contains(
                    "modules, sources, auth, owners, readers, participants, inventory_repository, mirrors, secrets, file_signing, telemetry, refused_crawlers and ci"
                ),
            "{unknown}"
        );
        let sources = json!({"github.com/rawkode": "ghcr.io/rawkode"});
        assert!(
            refused(json!({"sources": sources, "modules": ["example.com/x@v0.1.0"]}))
                .contains("no source serves example.com/x@v0.1.0")
        );
        // A prefix matches whole path elements only.
        assert!(
            refused(json!({"sources": sources, "modules": ["github.com/rawkodex/y@v0.1.0"]}))
                .contains("no source")
        );
        for unversioned in [
            "github.com/rawkode/x",
            "github.com/rawkode/x@v0",
            "github.com/rawkode/x@0.1.0",
            "github.com/rawkode/x@latest",
        ] {
            assert!(
                refused(json!({"sources": sources, "modules": [unversioned]})).contains("version"),
                "{unversioned}"
            );
        }
        for bad in [
            json!({"sources": sources, "modules": ["rawkode/x@v0.1.0"]}),
            json!({"sources": sources, "modules": ["github.com/Rawkode/x@v0.1.0"]}),
            json!({"sources": sources, "modules": [1]}),
            json!({"sources": sources, "modules": "github.com/rawkode/x@v0.1.0"}),
            json!({"sources": sources, "modules": ["github.com/rawkode/x@v0.1.0", "github.com/rawkode/x@v0.1.0"]}),
            json!({"sources": {"github.com/rawkode": "https://ghcr.io"}}),
            json!({"sources": {"github.com/rawkode": "ghcr.io+maybe"}}),
            json!({"sources": {"github.com/rawkode": 1}}),
            json!({"sources": {"GitHub": "ghcr.io"}}),
            json!({"registry": "ghcr.io"}),
            json!([]),
        ] {
            assert!(parse(bad.clone()).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_mirror_known_hosts() {
        let refused = |value: Value| parse(value).expect_err("refused").to_string();
        let line = "git.example.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
        let deployment =
            parse(json!({"owners": [OWNER], "mirrors": {"known_hosts": [line]}})).expect("valid");
        assert_eq!(deployment.mirror_known_hosts, [line]);
        for (mirrors, expected) in [
            (json!({"known_hosts": "x"}), "not a list"),
            (
                json!({"known_hosts": ["git.example.com"]}),
                "not a known_hosts line",
            ),
            (json!({"github": {}}), "mirrors has known_hosts"),
        ] {
            let error = refused(json!({"owners": [OWNER], "mirrors": mirrors}));
            assert!(error.contains(expected), "{mirrors}: {error}");
        }
    }

    #[test]
    fn reads_oidc_providers() {
        let parsed = |provider: Value| {
            parse(json!({"auth": {"oidc": {"corp": provider}}, "owners": ["corp:sub:1"]}))
                .map_err(|error| error.to_string())
        };
        let corp = parsed(json!({
            "issuer": "https://id.example.com/realms/corp",
            "client_id": "tartan",
            "scopes": ["email", "groups", "email"],
        }))
        .expect("valid");
        assert_eq!(corp.oidc["corp"].name, "corp", "the id names it by default");
        assert_eq!(corp.oidc["corp"].scopes, ["openid", "email", "groups"]);
        assert!(!corp.oidc["corp"].public, "confidential by default");
        let academy = parsed(json!({
            "issuer": "https://id.rawkode.academy",
            "client_id": "tartan",
            "public": true,
        }))
        .expect("a public client");
        assert!(academy.oidc["corp"].public);
        assert!(
            parsed(json!({"issuer": "http://127.0.0.1:9400/oidc", "client_id": "x"})).is_ok(),
            "plain http on loopback"
        );
        for (provider, message) in [
            (json!({"client_id": "x"}), "issuer is required"),
            (
                json!({"issuer": "https://id.example.com"}),
                "client_id is required",
            ),
            (
                json!({"issuer": "http://id.example.com", "client_id": "x"}),
                "is not https",
            ),
            (
                json!({"issuer": "https://id.example.com?x=1", "client_id": "x"}),
                "has a query",
            ),
            (
                json!({"issuer": "https://id.example.com", "client_id": "x", "client_secret": "s"}),
                "TARTAN_OIDC_CORP_CLIENT_SECRET",
            ),
            (
                json!({"issuer": "https://id.example.com", "client_id": "x", "scopes": [""]}),
                "is not a scope",
            ),
            (
                json!({"issuer": "https://id.example.com", "client_id": "x", "public": "yes"}),
                "public is \"yes\", not true or false",
            ),
        ] {
            let error = parsed(provider).expect_err("refused");
            assert!(error.contains(message), "{error}");
        }
        let bad_id = parse(json!({
            "auth": {"oidc": {"did": {"issuer": "https://x.example", "client_id": "x"}}},
            "owners": ["did:web:rawkode.dev"],
        }))
        .expect_err("refused")
        .to_string();
        assert!(bad_id.contains("auth.oidc.did"), "{bad_id}");
        assert!(parse(json!({"auth": {"saml": {}}, "owners": ["did:web:rawkode.dev"]})).is_err());
        assert_eq!(
            oidc_secret_variable("dev-net"),
            "TARTAN_OIDC_DEV_NET_CLIENT_SECRET"
        );
    }

    #[test]
    fn refuses_cue_that_does_not_evaluate() {
        let dir = tempfile::tempdir().expect("temp dir");
        write(
            dir.path(),
            "forge.cue",
            "package forge\nmodules: [1] & [2]\n",
        );
        assert!(matches!(
            load(dir.path()),
            Err(DeploymentError::Evaluation(_))
        ));
        write(
            dir.path(),
            "forge.cue",
            "package forge\nmodules: [string]\n",
        );
        assert!(
            load(dir.path())
                .expect_err("not concrete")
                .to_string()
                .contains("modules[0] is not concrete")
        );
        assert!(matches!(
            load(&dir.path().join("missing.cue")),
            Err(DeploymentError::Read { .. })
        ));
    }

    #[test]
    fn parses_ci_configuration_and_all_oidc_providers() {
        let digest_image = "ghcr.io/rawkode-academy/tartan-runner@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

        // Disabled default when ci block is minimal.
        let minimal = parse(json!({
            "owners": [OWNER],
            "ci": {},
        }))
        .expect("minimal ci");
        let ci = minimal.ci.expect("ci present");
        assert_eq!(ci.max_concurrent, DEFAULT_CI_MAX_CONCURRENT);
        assert_eq!(ci.default_deadline_secs, DEFAULT_CI_DEADLINE_SECS);
        assert_eq!(ci.backend, CiBackendConfig::Disabled);
        assert!(ci.allowed_repos.is_empty());

        // Namespace + Fly OIDC provider loaded from CUE.
        let dir = tempfile::tempdir().expect("temp dir");
        write(
            dir.path(),
            "forge.cue",
            &format!(
                r#"package forge

owners: [{OWNER:?}]
ci: {{
	max_concurrent: 4
	default_deadline_secs: 600
	allowed_repos: ["01m9rnqh7xpjn7v7rm8d6a8tsp"]
	runner_image: {digest_image:?}
	cuenv_pin: "v0.27.1"
	backend: namespace: {{
		region_endpoint: "https://eu.compute.namespaceapis.com"
		iam_endpoint: "https://iam.namespaceapis.com"
		tenant_id: "tenant_123"
		egress_allowlist: ["code.rawkode.academy:443", "cache.example.com:443"]
		auth: {{
			kind: "oidc"
			provider: {{
				kind: "fly"
			}}
		}}
	}}
}}
"#
            ),
        );
        let loaded = load(dir.path()).expect("valid cue");
        let ci = loaded.ci.expect("ci");
        assert_eq!(ci.max_concurrent, 4);
        assert_eq!(ci.default_deadline_secs, 600);
        assert!(ci.is_repo_allowed("01m9rnqh7xpjn7v7rm8d6a8tsp"));
        assert!(!ci.is_repo_allowed("01m9rnqh7xpjn7v7rm8d6a8tsq"));
        // An address stops being the repository's when it moves.
        for address in ["acme", "acme/app", "acme/*"] {
            write(
                dir.path(),
                "forge.cue",
                &format!(
                    "package forge\n\nowners: [{OWNER:?}]\nci: allowed_repos: [{address:?}]\n"
                ),
            );
            let error = load(dir.path()).expect_err("an address").to_string();
            assert!(error.contains("repository's id"), "{error}");
        }
        assert_eq!(
            ci.backend,
            CiBackendConfig::Namespace(Box::new(NamespaceBackendConfig {
                runner: Default::default(),
                region_endpoint: "https://eu.compute.namespaceapis.com".into(),
                iam_endpoint: "https://iam.namespaceapis.com".into(),
                tenant_id: "tenant_123".into(),
                egress_allowlist: vec![
                    "code.rawkode.academy:443".into(),
                    "cache.example.com:443".into(),
                ],
                auth: NamespaceAuthConfig::Oidc {
                    audience: DEFAULT_NAMESPACE_OIDC_AUDIENCE.into(),
                    provider: OidcTokenProviderConfig::Fly {
                        socket: DEFAULT_FLY_OIDC_SOCKET.into(),
                    },
                },
            }))
        );

        // File, HTTP, self_issuer, and dev static_token providers.
        for auth in [
            json!({
                "kind": "oidc",
                "audience": "custom.aud",
                "provider": {"kind": "file", "path": "/var/run/secrets/oidc/token"},
            }),
            json!({
                "kind": "oidc",
                "provider": {
                    "kind": "http",
                    "url": "https://metadata.internal/token",
                    "method": "POST",
                    "audience_param": "aud",
                    "audience_field": "audience",
                    "response_field": "access_token",
                    "auth_env": "METADATA_AUTH_HEADER",
                },
            }),
            json!({
                "kind": "oidc",
                "provider": {
                    "kind": "self_issuer",
                    "issuer": "https://code.rawkode.academy",
                    "subject": "tartan:ci:prod",
                    "key_file_env": "TARTAN_CI_OIDC_KEY_FILE",
                    "ttl_secs": 180,
                },
            }),
            json!({
                "kind": "static_token",
                "token_env": "TARTAN_NAMESPACE_DEV_TOKEN",
            }),
        ] {
            let parsed = parse(json!({
                "owners": [OWNER],
                "ci": {
                    "runner_image": digest_image,
                    "cuenv_pin": "v0.27.1",
                    "backend": {
                        "kind": "namespace",
                        "region_endpoint": "https://eu.compute.namespaceapis.com",
                        "iam_endpoint": "https://iam.namespaceapis.com",
                        "tenant_id": "tenant_123",
                        "auth": auth,
                    },
                },
            }));
            assert!(parsed.is_ok(), "expected valid auth: {parsed:?}");
        }
    }

    #[test]
    fn reads_where_namespace_attempts_run() {
        let digest_image = "ghcr.io/rawkode-academy/tartan-runner@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let ci = |runner: Option<&str>| {
            let mut backend = json!({
                "region_endpoint": "https://eu.compute.namespaceapis.com",
                "iam_endpoint": "https://iam.namespaceapis.com",
                "tenant_id": "tenant_123",
                "auth": {"kind": "static_token", "token_env": "NSC_TOKEN"},
            });
            if let Some(runner) = runner {
                backend["runner"] = json!(runner);
            }
            parse(json!({
                "owners": [OWNER],
                "ci": {
                    "runner_image": digest_image,
                    "cuenv_pin": "0.94.0",
                    "backend": {"namespace": backend},
                },
            }))
        };
        let runner = |runner: Option<&str>| match ci(runner).expect("valid").ci.expect("ci").backend
        {
            CiBackendConfig::Namespace(ns) => ns.runner,
            CiBackendConfig::Disabled => panic!("namespace backend expected"),
        };
        assert_eq!(runner(None), RunnerPlacement::Container);
        assert_eq!(runner(Some("container")), RunnerPlacement::Container);
        assert_eq!(runner(Some("vm")), RunnerPlacement::Vm);
        assert!(
            ci(Some("microvm"))
                .expect_err("refused")
                .to_string()
                .contains("expected \"container\" or \"vm\"")
        );
    }

    #[test]
    fn refuses_invalid_ci_configuration_and_literal_secrets() {
        let digest_image = "ghcr.io/rawkode-academy/tartan-runner@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let refused = |ci: Value| {
            parse(json!({"owners": [OWNER], "ci": ci}))
                .expect_err("must be refused")
                .to_string()
        };

        // Zero concurrency / out-of-bounds deadline.
        assert!(refused(json!({"max_concurrent": 0})).contains("must be between"));
        assert!(refused(json!({"default_deadline_secs": 10})).contains("must be between"));
        assert!(refused(json!({"default_deadline_secs": 7200})).contains("must be between"));

        // Unknown field rejected (closed schema).
        assert!(refused(json!({"extra_field": true})).contains("is not a setting"));

        // Tags, digests, and registry ports are accepted.
        for image in [
            "nscr.io/dbjdlqg1sjeoq/tartan-ci-pilot:latest",
            "localhost:5000/ci/runner:2026-12-19",
            "ghcr.io/rawkode-academy/tartan-runner:v1@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        ] {
            let parsed = parse(json!({"owners": [OWNER], "ci": {"runner_image": image}}));
            assert!(parsed.is_ok(), "{image}: {parsed:?}");
        }

        // A runner image must name a tag or a digest; a bare name is ambiguous.
        assert!(
            refused(json!({"runner_image": "ghcr.io/rawkode-academy/tartan-runner"}))
                .contains("must name a tag")
        );
        assert!(
            refused(json!({"runner_image": "ghcr.io/rawkode-academy/tartan-runner:"}))
                .contains("must name a tag")
        );

        // Missing runner_image or cuenv_pin when namespace backend enabled.
        let ns_auth = json!({"kind": "static_token", "token_env": "NSC_TOKEN"});
        assert!(
            refused(json!({
                "cuenv_pin": "v0.27.1",
                "backend": {
                    "kind": "namespace",
                    "region_endpoint": "https://eu.compute.namespaceapis.com",
                    "iam_endpoint": "https://iam.namespaceapis.com",
                    "tenant_id": "t1",
                    "auth": ns_auth,
                },
            }))
            .contains("ci.runner_image is required")
        );
        assert!(
            refused(json!({
                "runner_image": digest_image,
                "backend": {
                    "kind": "namespace",
                    "region_endpoint": "https://eu.compute.namespaceapis.com",
                    "iam_endpoint": "https://iam.namespaceapis.com",
                    "tenant_id": "t1",
                    "auth": ns_auth,
                },
            }))
            .contains("ci.cuenv_pin is required")
        );

        // Literal secrets refused everywhere in ci!
        for bad_secret in [
            json!({"token": "super-secret"}),
            json!({
                "runner_image": digest_image,
                "cuenv_pin": "v0.27.1",
                "backend": {
                    "kind": "namespace",
                    "region_endpoint": "https://eu.compute.namespaceapis.com",
                    "iam_endpoint": "https://iam.namespaceapis.com",
                    "tenant_id": "t1",
                    "auth": {
                        "kind": "static_token",
                        "token": "nsc_literal_secret_not_allowed",
                    },
                },
            }),
            json!({
                "runner_image": digest_image,
                "cuenv_pin": "v0.27.1",
                "backend": {
                    "kind": "namespace",
                    "region_endpoint": "https://eu.compute.namespaceapis.com",
                    "iam_endpoint": "https://iam.namespaceapis.com",
                    "tenant_id": "t1",
                    "auth": {
                        "kind": "oidc",
                        "provider": {
                            "kind": "self_issuer",
                            "issuer": "https://code.rawkode.academy",
                            "subject": "tartan",
                            "private_key": "-----BEGIN EC PRIVATE KEY-----",
                        },
                    },
                },
            }),
        ] {
            let err = refused(bad_secret);
            assert!(err.contains("literal secrets are forbidden"), "{err}");
        }

        // Passing a literal secret string into *_env is refused by env var regex.
        let bad_env = refused(json!({
            "runner_image": digest_image,
            "cuenv_pin": "v0.27.1",
            "backend": {
                "kind": "namespace",
                "region_endpoint": "https://eu.compute.namespaceapis.com",
                "iam_endpoint": "https://iam.namespaceapis.com",
                "tenant_id": "t1",
                "auth": {
                    "kind": "static_token",
                    "token_env": "nsc_live_secret_value",
                },
            },
        }));
        assert!(bad_env.contains("environment variable name"), "{bad_env}");

        // Self-issuer ttl > 300 refused.
        let bad_ttl = refused(json!({
            "runner_image": digest_image,
            "cuenv_pin": "v0.27.1",
            "backend": {
                "kind": "namespace",
                "region_endpoint": "https://eu.compute.namespaceapis.com",
                "iam_endpoint": "https://iam.namespaceapis.com",
                "tenant_id": "t1",
                "auth": {
                    "kind": "oidc",
                    "provider": {
                        "kind": "self_issuer",
                        "issuer": "https://code.rawkode.academy",
                        "subject": "tartan",
                        "key_file_env": "TARTAN_KEY_FILE",
                        "ttl_secs": 301,
                    },
                },
            },
        }));
        assert!(bad_ttl.contains("must be between 1 and 300"), "{bad_ttl}");
    }

    #[test]
    fn validates_ports_fido2_known_hosts_egress_and_get_audience_field() {
        // Registry host ports strictly 1..=65535.
        assert!("registry.example.com:443".parse::<Source>().is_ok());
        assert!("registry.example.com:65535".parse::<Source>().is_ok());
        assert!("[::1]:5000".parse::<Source>().is_ok());
        assert!("registry.example.com:0".parse::<Source>().is_err());
        assert!("registry.example.com:65536".parse::<Source>().is_err());
        assert!("registry.example.com:99999".parse::<Source>().is_err());

        // FIDO2 SSH key types accepted in known_hosts.
        assert!(valid_known_host(
            "git.example.com sk-ssh-ed25519@openssh.com AAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY29t"
        ));
        assert!(valid_known_host(
            "git.example.com sk-ecdsa-sha2-nistp256@openssh.com AAAAInNrLWVjZHNhLXNoYTItbmlzdHAyNTZAb3BlbnNzaC5jb20="
        ));

        let digest_image = "ghcr.io/rawkode/ci@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        // Reject invalid egress_allowlist entries.
        for bad in [
            "https://example.com",
            "example.com/path",
            "example.com:0",
            "example.com:65536",
            "-bad.example.com:443",
        ] {
            let err = parse(json!({
                "owners": [OWNER],
                "ci": {
                    "runner_image": digest_image,
                    "cuenv_pin": "v0.27.1",
                    "backend": {
                        "kind": "namespace",
                        "region_endpoint": "https://eu.compute.namespaceapis.com",
                        "iam_endpoint": "https://iam.namespaceapis.com",
                        "tenant_id": "t1",
                        "egress_allowlist": [bad],
                        "auth": { "kind": "static_token", "token_env": "TOKEN" },
                    },
                },
            }))
            .expect_err(bad);
            assert!(err.to_string().contains("egress_allowlist"), "{bad}: {err}");
        }

        // Accept valid egress_allowlist entries (host, host:port, wildcard, IPv4, [IPv6]:port).
        parse(json!({
            "owners": [OWNER],
            "ci": {
                "runner_image": digest_image,
                "cuenv_pin": "v0.27.1",
                "backend": {
                    "kind": "namespace",
                    "region_endpoint": "https://eu.compute.namespaceapis.com",
                    "iam_endpoint": "https://iam.namespaceapis.com",
                    "tenant_id": "t1",
                    "egress_allowlist": [
                        "code.rawkode.academy:443",
                        "*.npmjs.org:443",
                        "cache.example.com",
                        "1.1.1.1:443",
                        "[2001:db8::1]:443",
                    ],
                    "auth": { "kind": "static_token", "token_env": "TOKEN" },
                },
            },
        }))
        .expect("valid egress_allowlist");

        // Reject audience_field on GET HTTP OIDC provider.
        let err = parse(json!({
            "owners": [OWNER],
            "ci": {
                "runner_image": digest_image,
                "cuenv_pin": "v0.27.1",
                "backend": {
                    "kind": "namespace",
                    "region_endpoint": "https://eu.compute.namespaceapis.com",
                    "iam_endpoint": "https://iam.namespaceapis.com",
                    "tenant_id": "t1",
                    "auth": {
                        "kind": "oidc",
                        "provider": {
                            "kind": "http",
                            "url": "https://oidc.example.com/token",
                            "method": "GET",
                            "audience_field": "aud",
                        },
                    },
                },
            },
        }))
        .expect_err("audience_field on GET must fail");
        assert!(err.to_string().contains("audience_field"), "{err}");
    }
}
