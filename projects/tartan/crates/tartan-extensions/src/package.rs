use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::EXTENSION_API;
use crate::contributions::{Contributes, Right, valid_contribution_id};
use crate::files::Files;
use crate::runtime::{CallEntry, CallLimits};

/// The parts of an extension's `tartan.json` this host reads. Other fields are kept in
/// [`Manifest::raw`] for the forge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// The extension's id, such as `issues.tartan.rawkode.academy`.
    pub id: String,
    /// The display name.
    pub name: String,
    /// The package version (semver).
    pub version: String,
    /// The extension API the component targets.
    pub api: String,
    /// Where the extension's data lives.
    pub storage: Storage,
    /// The extensions this one needs installed beside it on the same repository, by id. A
    /// configuration installing this package without them is refused.
    #[serde(default)]
    pub requires: Vec<String>,
    /// The events the extension receives through `on-event`.
    #[serde(default)]
    pub subscribe: Vec<Subscription>,
    /// The decisions the extension takes part in through `gate`.
    #[serde(default)]
    pub gates: BTreeSet<GatePoint>,
    /// Capabilities requested by the extension (checked against component imports at publish
    /// time and enforced on calls).
    #[serde(default)]
    pub permissions: Permissions,
    /// Consumer projections, each narrowing one existing permissions.calls entry.
    #[serde(
        default,
        rename = "readContracts",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub read_contracts: Vec<crate::ReadContract>,
    /// The permissions a repository's `access` can give people for this extension, by name.
    /// `open` of `pulls.tartan.rawkode.academy` is `pulls.open` there.
    #[serde(default)]
    pub access: BTreeMap<String, AccessPermission>,
    /// Where the extension may push the repository to.
    #[serde(default)]
    pub egress: Egress,
    /// The files the extension keeps in the forge's bucket, and their addresses.
    #[serde(default)]
    pub files: Option<Files>,
    /// Optional per-call resource limits (clamped to host maxima).
    #[serde(default)]
    pub limits: ManifestLimits,
    /// The pages, slot contributions, actions and commands it contributes, checked against
    /// the slot catalogue.
    #[serde(skip)]
    pub contributes: Contributes,
    /// The whole manifest as published.
    #[serde(skip)]
    pub raw: serde_json::Value,
}

/// Capabilities declared in a manifest's `permissions` object.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    /// Other extensions' tools this extension may call: target extension id to tool names.
    #[serde(default)]
    pub calls: BTreeMap<String, Vec<String>>,
    /// What the extension may do with the repository's Git refs.
    #[serde(default)]
    pub git: BTreeSet<GitPermission>,
    /// What the extension may do with the repository's CI.
    #[serde(default)]
    pub builds: BTreeSet<BuildPermission>,
    /// Public signed-statement verification. Never grants access to a private key.
    #[serde(default)]
    pub statements: BTreeSet<StatementPermission>,
}

/// A permission of the extension's own, declared in a manifest's `access`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessPermission {
    /// What it lets people do.
    pub description: String,
    /// What the extension may do with Git for somebody who has it and lacks the `write` right:
    /// `update` for `git.update`, `tag` for `git.create-tag`, `push` for making deploy keys.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub git: BTreeSet<GitPermission>,
}

/// The Git hosts an installation may reach, worked out from its configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Egress {
    /// The settings that hold Git remotes, as dot-separated paths in which `*` stands for every
    /// field of a struct, such as `mirrors.*.url`.
    #[serde(default)]
    pub from: Vec<String>,
}

/// The values at `path` in `settings`; the settings themselves for an empty one.
fn select<'a>(settings: &'a serde_json::Value, path: &str) -> Vec<&'a serde_json::Value> {
    let parts = path.split('.').filter(|part| !part.is_empty());
    parts.fold(vec![settings], |found, part| {
        found
            .into_iter()
            .filter_map(serde_json::Value::as_object)
            .flat_map(|fields| {
                fields
                    .iter()
                    .filter(move |(name, _)| part == "*" || *name == part)
                    .map(|(_, value)| value)
            })
            .collect()
    })
}

impl Egress {
    /// The remotes that `settings` names.
    pub fn remotes<'a>(&self, settings: &'a serde_json::Value) -> Vec<&'a str> {
        self.from
            .iter()
            .flat_map(|path| select(settings, path))
            .filter_map(serde_json::Value::as_str)
            .collect()
    }

    /// The branches of the repository that `settings` has pushed to those remotes, each a name
    /// or the start of some followed by `*`: the list `branches` beside each remote's setting,
    /// or `main` for a remote without one.
    pub fn branches(&self, settings: &serde_json::Value) -> BTreeSet<String> {
        let mut branches = BTreeSet::new();
        for path in &self.from {
            let (parent, name) = path.rsplit_once('.').unwrap_or(("", path));
            for remote in select(settings, parent) {
                if remote.get(name).is_none_or(serde_json::Value::is_null) {
                    continue;
                }
                let listed = remote["branches"].as_array().into_iter().flatten();
                let mut listed = listed
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .peekable();
                if listed.peek().is_none() {
                    branches.insert("main".to_owned());
                }
                branches.extend(listed);
            }
        }
        branches
    }
}

/// A decision the forge asks extensions about before it acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum GatePoint {
    /// Whether refs of the repository may move.
    #[serde(rename = "ref.update")]
    RefUpdate,
    /// Whether a CI run may start in the environment its pipeline names.
    #[serde(rename = "ci.start")]
    CiStart,
    /// Whether a push's CI runs have anything to do, before they join the queue.
    #[serde(rename = "ci.select")]
    CiSelect,
}

impl GatePoint {
    /// The `point` that `gate` receives.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RefUpdate => "ref.update",
            Self::CiStart => "ci.start",
            Self::CiSelect => "ci.select",
        }
    }
}

/// A capability on public AT Protocol statements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatementPermission {
    /// Prove a set of signatures on an exact payload.
    Verify,
}

/// One use of the `builds` import a manifest's `permissions.builds` allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildPermission {
    /// List the pipelines.
    Read,
    /// Start one on the default branch.
    Start,
}

/// One use of the `git` import a manifest's `permissions.git` allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitPermission {
    /// Read where a branch or tag points.
    Read,
    /// Move a branch, as the person a call acts for.
    Update,
    /// Create a tag, as the person a call acts for.
    Tag,
    /// Push the repository to the remotes its configuration names (see [`Egress`]).
    Push,
    /// Copy a branch of another repository, and let CI run for it.
    Fetch,
}

impl Permissions {
    /// Whether the manifest declares at least one callable tool on another extension.
    pub fn has_calls(&self) -> bool {
        self.calls.values().any(|tools| !tools.is_empty())
    }
}

/// Optional resource limits declared in a manifest's `limits` object.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestLimits {
    /// CPU budget in milliseconds for `render` and `badges`.
    #[serde(default)]
    pub render_cpu_ms: Option<u64>,
    /// CPU budget in milliseconds for `on-action`.
    #[serde(default)]
    pub action_cpu_ms: Option<u64>,
    /// CPU budget in milliseconds for `call-tool`.
    #[serde(default)]
    pub tool_cpu_ms: Option<u64>,
    /// CPU budget in milliseconds for `on-event`.
    #[serde(default)]
    pub event_cpu_ms: Option<u64>,
    /// CPU budget in milliseconds for `on-timer`.
    #[serde(default)]
    pub timer_cpu_ms: Option<u64>,
    /// CPU budget in milliseconds for `init`.
    #[serde(default)]
    pub init_cpu_ms: Option<u64>,
    /// CPU budget in milliseconds for `gate`.
    #[serde(default)]
    pub gate_cpu_ms: Option<u64>,
    /// Linear memory limit in MiB.
    #[serde(default)]
    pub memory_mb: Option<u64>,
    /// Linear memory limit in bytes.
    #[serde(default)]
    pub memory_bytes: Option<usize>,
    /// Wall-clock timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// An extension's storage declaration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Storage {
    /// One database per repository: the only scope, since every extension installs on
    /// repositories.
    pub scope: StorageScope,
    /// Migration files, relative to the package root, applied in order.
    #[serde(default)]
    pub migrations: Vec<String>,
}

/// The unit an installation keeps one database for. Every extension installs on repositories,
/// so a manifest declaring any other scope does not parse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StorageScope {
    /// One database per repository.
    Repo,
}

/// An event subscription: an event type pattern such as `ref.*`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    /// The pattern.
    pub event: String,
    /// Whether a new installation also receives the events recorded before it. Without it, an
    /// installation starts with the first event after the push that installed it.
    #[serde(default)]
    pub history: bool,
    /// Subscribe only at the repository root, even when projects install the same package.
    #[serde(default, rename = "repositoryOnly")]
    pub repository_only: bool,
}

/// A packaged extension: its manifest, its component and its migrations.
#[derive(Clone, Debug)]
pub struct ExtensionPackage {
    /// The manifest.
    pub manifest: Manifest,
    /// The component's bytes.
    pub component: Vec<u8>,
    /// Each migration's path and SQL, in order.
    pub migrations: Vec<(String, String)>,
}

/// Why a package was refused.
#[derive(Debug, thiserror::Error)]
pub enum PackageError {
    /// A file could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The file.
        path: String,
        /// Why.
        source: std::io::Error,
    },
    /// The manifest is invalid.
    #[error("tartan.json: {0}")]
    Manifest(String),
    /// The package's files do not match its manifest.
    #[error("{0}")]
    Files(String),
}

/// The component's file name in a package directory.
pub const COMPONENT_FILE: &str = "component.wasm";

impl ExtensionPackage {
    /// Reads a package directory: `tartan.json`, `component.wasm` and the manifest's migrations.
    pub fn from_dir(dir: &Path) -> Result<Self, PackageError> {
        let read = |name: &str| {
            std::fs::read(dir.join(name)).map_err(|source| PackageError::Io {
                path: dir.join(name).display().to_string(),
                source,
            })
        };
        let manifest = read("tartan.json")?;
        let component = read(COMPONENT_FILE)?;
        let manifest = Manifest::parse(&manifest)?;
        let mut migrations = Vec::new();
        for path in &manifest.storage.migrations {
            let bytes = read(path)?;
            let script = String::from_utf8(bytes)
                .map_err(|_| PackageError::Manifest(format!("{path} is not UTF-8")))?;
            migrations.push((path.clone(), script));
        }
        Ok(Self {
            manifest,
            component,
            migrations,
        })
    }

    /// Reads a package from a CUE module's files, by path: `tartan.json`, `component.wasm` and
    /// the manifest's migrations. Other files belong to the module, but every `.sql` file must
    /// be one of the manifest's migrations, so none is silently left out of the package.
    pub fn from_module_files(files: &BTreeMap<String, Vec<u8>>) -> Result<Self, PackageError> {
        let read = |path: &str| {
            files
                .get(path)
                .cloned()
                .ok_or_else(|| PackageError::Files(format!("the module has no {path}")))
        };
        let manifest = Manifest::parse(&read("tartan.json")?)?;
        let component = read(COMPONENT_FILE)?;
        let unlisted: Vec<&String> = files
            .keys()
            .filter(|path| path.ends_with(".sql") && !manifest.storage.migrations.contains(path))
            .collect();
        if !unlisted.is_empty() {
            return Err(PackageError::Files(format!(
                "migrations {unlisted:?} are not in the manifest's {:?}",
                manifest.storage.migrations
            )));
        }
        let mut migrations = Vec::new();
        for path in &manifest.storage.migrations {
            let script = String::from_utf8(read(path)?)
                .map_err(|_| PackageError::Files(format!("{path} is not UTF-8")))?;
            migrations.push((path.clone(), script));
        }
        Ok(Self {
            manifest,
            component,
            migrations,
        })
    }

    /// The SHA-256 of the canonical manifest bytes, the component and the migrations, hex-encoded.
    /// Each part is length-prefixed, so no two packages share a digest by shifting bytes between
    /// parts.
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        let mut part = |bytes: &[u8]| {
            hasher.update((bytes.len() as u64).to_be_bytes());
            hasher.update(bytes);
        };
        part(&self.manifest.canonical_bytes());
        part(&self.component);
        for (path, script) in &self.migrations {
            part(path.as_bytes());
            part(script.as_bytes());
        }
        hex::encode(hasher.finalize())
    }
}

impl Manifest {
    /// Parses and checks a `tartan.json`.
    pub fn parse(bytes: &[u8]) -> Result<Self, PackageError> {
        let raw: serde_json::Value = serde_json::from_slice(bytes)
            .map_err(|error| PackageError::Manifest(error.to_string()))?;
        let mut manifest: Manifest = serde_json::from_value(raw.clone())
            .map_err(|error| PackageError::Manifest(error.to_string()))?;
        manifest.contributes =
            Contributes::parse(raw.get("contributes")).map_err(PackageError::Manifest)?;
        manifest.raw = raw;
        if manifest.api != EXTENSION_API {
            return Err(PackageError::Manifest(format!(
                "api {:?} is not {EXTENSION_API}",
                manifest.api
            )));
        }
        if !valid_id(&manifest.id) {
            return Err(PackageError::Manifest(format!("id {:?}", manifest.id)));
        }
        if !valid_semver(&manifest.version) {
            return Err(PackageError::Manifest(format!(
                "version {:?} is not valid semver",
                manifest.version
            )));
        }
        for (index, required) in manifest.requires.iter().enumerate() {
            if !valid_id(required)
                || *required == manifest.id
                || manifest.requires[..index].contains(required)
            {
                return Err(PackageError::Manifest(format!(
                    "requires {required:?}: an extension id other than the package's own, \
                     listed once"
                )));
            }
        }
        let mut seen_migrations = BTreeSet::new();
        for path in &manifest.storage.migrations {
            let safe = !path.is_empty()
                && !path.starts_with('/')
                && !path.ends_with('/')
                && !path.contains('\\')
                && !path.contains('\0')
                && path
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..");
            if !safe {
                return Err(PackageError::Manifest(format!("migration path {path:?}")));
            }
            if !seen_migrations.insert(path.as_str()) {
                return Err(PackageError::Manifest(format!(
                    "duplicate migration path {path:?}"
                )));
            }
        }
        for (target, tools) in &manifest.permissions.calls {
            if !valid_id(target) {
                return Err(PackageError::Manifest(format!(
                    "permissions.calls target {target:?} is not a valid extension id"
                )));
            }
            let mut seen_tools = BTreeSet::new();
            for tool in tools {
                if !valid_contribution_id(tool) {
                    return Err(PackageError::Manifest(format!(
                        "permissions.calls[{target:?}]: invalid tool name {tool:?}"
                    )));
                }
                if !seen_tools.insert(tool.as_str()) {
                    return Err(PackageError::Manifest(format!(
                        "permissions.calls[{target:?}]: duplicate tool {tool:?}"
                    )));
                }
            }
        }
        crate::reads::validate(&manifest).map_err(PackageError::Manifest)?;
        if manifest.permissions.git.contains(&GitPermission::Push)
            == manifest.egress.from.is_empty()
        {
            return Err(PackageError::Manifest(
                "permissions.git push and egress.from need each other".to_owned(),
            ));
        }
        for path in &manifest.egress.from {
            if path.split('.').any(str::is_empty) {
                return Err(PackageError::Manifest(format!("egress.from {path:?}")));
            }
        }
        manifest.check_access().map_err(PackageError::Manifest)?;
        manifest.check_files().map_err(PackageError::Manifest)?;
        check_limits(&manifest.limits)?;
        Ok(manifest)
    }

    /// Checks `access`, and that every `allow` names a permission of its own or of the forge.
    fn check_access(&self) -> Result<(), String> {
        for (name, permission) in &self.access {
            if !tartan_config::access::valid_name(name) {
                return Err(format!(
                    "access: {name:?} is not a name (lower case letters, digits and -)"
                ));
            }
            if permission.description.trim().is_empty() {
                return Err(format!("access.{name} has no description"));
            }
            let undeclared = permission.git.difference(&self.permissions.git).next();
            if let Some(git) = undeclared {
                return Err(format!(
                    "access.{name}: git {git:?} is not in permissions.git"
                ));
            }
        }
        for (at, names) in self.contributes.allowed() {
            for name in names {
                let known = self.access.contains_key(&name)
                    || tartan_config::access::CORE.contains(&name.as_str());
                if !known {
                    return Err(format!(
                        "contributes.{at}: allow {name:?} is neither in access nor a permission \
                         of the forge"
                    ));
                }
            }
        }
        Ok(())
    }

    /// Checks `files` against the permissions and tools the manifest declares.
    fn check_files(&self) -> Result<(), String> {
        let Some(files) = &self.files else {
            return Ok(());
        };
        let access = self.access.keys().map(String::as_str).collect();
        let tools = self.contributes.tools.iter();
        let tools = tools
            .filter(|tool| Right::tool_access(tool) == Right::Read)
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        files.check(&access, &tools)
    }

    /// Canonical UTF-8 JSON bytes of this manifest: every object's keys are sorted
    /// lexicographically regardless of `serde_json` map ordering features.
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_canonical_json(&self.raw, &mut out);
        out
    }

    /// Computes the [`CallLimits`] for `entry`, honoring manifest-declared CPU/memory/timeout
    /// limits clamped to host maxima.
    pub fn limits_for(&self, entry: CallEntry) -> CallLimits {
        let mut limits = CallLimits::default();
        let cpu_ms = match entry {
            CallEntry::Render | CallEntry::Badges => self.limits.render_cpu_ms,
            CallEntry::Action => self.limits.action_cpu_ms,
            CallEntry::Tool => self.limits.tool_cpu_ms,
            CallEntry::Event => self.limits.event_cpu_ms,
            CallEntry::Timer => self.limits.timer_cpu_ms,
            CallEntry::Init => self.limits.init_cpu_ms,
            CallEntry::Gate => self.limits.gate_cpu_ms,
        };
        if let Some(ms) = cpu_ms {
            limits.fuel = ms.saturating_mul(CallLimits::FUEL_PER_CPU_MS);
            if self.limits.timeout_ms.is_none() {
                limits.timeout =
                    Duration::from_millis(ms.saturating_mul(10)).max(Duration::from_millis(100));
            }
        }
        if let Some(ms) = self.limits.timeout_ms {
            limits.timeout = Duration::from_millis(ms);
        }
        if let Some(bytes) = self.limits.memory_bytes {
            limits.memory_bytes = bytes;
        } else if let Some(mb) = self.limits.memory_mb {
            limits.memory_bytes =
                usize::try_from(mb.saturating_mul(1 << 20)).unwrap_or(CallLimits::MAX_MEMORY_BYTES);
        }
        limits.clamped()
    }

    /// Checks the publish-time `import ⊆ permissions` invariant: every WIT interface imported by
    /// the compiled component must be permitted by this manifest.
    pub fn check_imports<I, S>(&self, imports: I) -> Result<(), PackageError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for import in imports {
            let name = import.as_ref();
            match name {
                "tartan:ext/types@0.2.0"
                | "tartan:ext/host@0.2.0"
                | "tartan:ext/sql@0.2.0"
                | "tartan:ext/kv@0.2.0"
                | "tartan:ext/effects@0.2.0" => {}
                "tartan:ext/calls@0.2.0" => {
                    if !self.permissions.has_calls() {
                        return Err(PackageError::Manifest(
                            "component imports tartan:ext/calls@0.2.0 without declaring permissions.calls"
                                .to_owned(),
                        ));
                    }
                }
                "tartan:ext/git@0.2.0" => {
                    if self.permissions.git.is_empty() {
                        return Err(PackageError::Manifest(
                            "component imports tartan:ext/git@0.2.0 without declaring permissions.git"
                                .to_owned(),
                        ));
                    }
                }
                "tartan:ext/statements@0.2.0" => {
                    if !self
                        .permissions
                        .statements
                        .contains(&StatementPermission::Verify)
                    {
                        return Err(PackageError::Manifest(
                            "component imports tartan:ext/statements@0.2.0 without permissions.statements.verify".into(),
                        ));
                    }
                }
                "tartan:ext/builds@0.2.0" => {
                    if self.permissions.builds.is_empty() {
                        return Err(PackageError::Manifest(
                            "component imports tartan:ext/builds@0.2.0 without declaring permissions.builds"
                                .to_owned(),
                        ));
                    }
                }
                other => {
                    return Err(PackageError::Manifest(format!(
                        "component imports interface {other:?} not permitted by manifest"
                    )));
                }
            }
        }
        Ok(())
    }
}

fn check_limits(limits: &ManifestLimits) -> Result<(), PackageError> {
    for (name, value) in [
        ("render_cpu_ms", limits.render_cpu_ms),
        ("action_cpu_ms", limits.action_cpu_ms),
        ("tool_cpu_ms", limits.tool_cpu_ms),
        ("event_cpu_ms", limits.event_cpu_ms),
        ("timer_cpu_ms", limits.timer_cpu_ms),
        ("init_cpu_ms", limits.init_cpu_ms),
        ("memory_mb", limits.memory_mb),
        ("timeout_ms", limits.timeout_ms),
    ] {
        if value == Some(0) {
            return Err(PackageError::Manifest(format!(
                "limits.{name} must be positive"
            )));
        }
    }
    if limits.memory_bytes == Some(0) {
        return Err(PackageError::Manifest(
            "limits.memory_bytes must be positive".to_owned(),
        ));
    }
    Ok(())
}

fn write_canonical_json(value: &serde_json::Value, out: &mut Vec<u8>) {
    match value {
        serde_json::Value::Null
        | serde_json::Value::Bool(_)
        | serde_json::Value::Number(_)
        | serde_json::Value::String(_) => {
            let _ = serde_json::to_writer(&mut *out, value);
        }
        serde_json::Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                write_canonical_json(item, out);
            }
            out.push(b']');
        }
        serde_json::Value::Object(map) => {
            out.push(b'{');
            let mut entries: Vec<(&String, &serde_json::Value)> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| a.as_bytes().cmp(b.as_bytes()));
            for (index, (key, val)) in entries.into_iter().enumerate() {
                if index > 0 {
                    out.push(b',');
                }
                let _ = serde_json::to_writer(&mut *out, key);
                out.push(b':');
                write_canonical_json(val, out);
            }
            out.push(b'}');
        }
    }
}

/// Whether `id` is an extension id: 1 to 64 lowercase letters, digits, `.`, `-` and `_`,
/// with no leading/trailing `.` and no `..`.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && !id.starts_with('.')
        && !id.ends_with('.')
        && !id.contains("..")
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_')
        })
}

/// Whether `version` is a strict SemVer 2.0.0 version string (`MAJOR.MINOR.PATCH[-pre][+build]`).
fn valid_semver(version: &str) -> bool {
    if version.is_empty() || version.len() > 128 {
        return false;
    }
    let (core_and_pre, build) = match version.split_once('+') {
        Some((left, right)) => (left, Some(right)),
        None => (version, None),
    };
    let (core, pre) = match core_and_pre.split_once('-') {
        Some((left, right)) => (left, Some(right)),
        None => (core_and_pre, None),
    };
    let mut parts = core.split('.');
    let (Some(major), Some(minor), Some(patch), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if !valid_numeric_ident(major) || !valid_numeric_ident(minor) || !valid_numeric_ident(patch) {
        return false;
    }
    if let Some(pre) = pre
        && !pre.split('.').all(|ident| {
            !ident.is_empty()
                && ident
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                && (!ident.bytes().all(|b| b.is_ascii_digit()) || valid_numeric_ident(ident))
        })
    {
        return false;
    }
    if let Some(build) = build
        && !build.split('.').all(|ident| {
            !ident.is_empty()
                && ident
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    {
        return false;
    }
    true
}

fn valid_numeric_ident(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s.len() == 1 || !s.starts_with('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_fields_the_host_reads() {
        let manifest = Manifest::parse(
            br#"{"schema":1,"id":"issues.tartan.rawkode.academy","name":"Issues","version":"0.4.0",
                "api":"tartan:ext@0.2.0","runtime":"wasm",
                "storage":{"scope":"repo","migrations":["migrations/0001_init.sql"]},
                "subscribe":[{"event":"ref.*"}]}"#,
        )
        .expect("valid");
        assert_eq!(manifest.storage.scope, StorageScope::Repo);
        assert!(manifest.requires.is_empty());
        assert_eq!(manifest.subscribe[0].event, "ref.*");
        assert_eq!(manifest.raw["runtime"], "wasm");
    }

    #[test]
    fn checks_contributions_when_parsed() {
        let manifest = |contributes: &str| {
            format!(
                r#"{{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{{"scope":"repo"}},"contributes":{contributes}}}"#
            )
        };
        let good = r#"{"pages":[{"id":"home","route":"","title":"Home"}],
            "slots":[{"slot":"repo.tab","id":"tab","page":"home"}]}"#;
        let parsed = Manifest::parse(manifest(good).as_bytes()).expect("valid");
        assert_eq!(parsed.contributes.slots[0].slot, "repo.tab");
        let bad = r#"{"slots":[{"slot":"repo.nowhere","id":"tab","render":"x"}]}"#;
        let error = Manifest::parse(manifest(bad).as_bytes()).expect_err("unknown slot");
        assert!(error.to_string().contains("catalogue"), "{error}");
    }

    #[test]
    fn the_first_party_manifests_declare_valid_contributions() {
        for (name, manifest) in [
            (
                "issues",
                include_str!("../../../extensions/issues/tartan.json"),
            ),
            (
                "kanban",
                include_str!("../../../extensions/kanban/tartan.json"),
            ),
            (
                "openspec",
                include_str!("../../../extensions/openspec/tartan.json"),
            ),
            ("adr", include_str!("../../../extensions/adr/tartan.json")),
            (
                "cuenv-build",
                include_str!("../../../extensions/cuenv-build/tartan.json"),
            ),
            (
                "fixture",
                include_str!("../../../extensions/fixture/tartan.json"),
            ),
            (
                "reviews",
                include_str!("../../../extensions/reviews/tartan.json"),
            ),
            (
                "delivery",
                include_str!("../../../extensions/delivery/tartan.json"),
            ),
            (
                "pulls",
                include_str!("../../../extensions/pulls/tartan.json"),
            ),
            (
                "releases",
                include_str!("../../../extensions/releases/tartan.json"),
            ),
            (
                "mirrors",
                include_str!("../../../extensions/mirrors/tartan.json"),
            ),
        ] {
            let parsed = Manifest::parse(manifest.as_bytes())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(
                !parsed.contributes.slots.is_empty(),
                "{name} contributes UI"
            );
        }
    }

    #[test]
    fn refuses_other_apis_and_escaping_paths() {
        let other = br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.1.0",
            "storage":{"scope":"repo"}}"#;
        assert!(Manifest::parse(other).is_err());
        for bad_path in [
            "../x.sql",
            "/abs.sql",
            "",
            "migrations\\0001.sql",
            "migrations//0001.sql",
            "./0001.sql",
            "migrations/",
        ] {
            let m = serde_json::json!({
                "id": "a", "name": "A", "version": "1.0.0", "api": "tartan:ext@0.2.0",
                "storage": {"scope": "repo", "migrations": [bad_path]}
            });
            assert!(
                Manifest::parse(&serde_json::to_vec(&m).expect("json")).is_err(),
                "migration path {bad_path:?}"
            );
        }
        let dup = br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
            "storage":{"scope":"repo","migrations":["migrations/0001.sql","migrations/0001.sql"]}}"#;
        assert!(Manifest::parse(dup).is_err());
    }

    #[test]
    fn rejects_invalid_ids_and_semver_versions() {
        for bad_id in ["", ".", "..", ".a", "a.", "a..b", "A", "a/b"] {
            let m = serde_json::json!({
                "id": bad_id, "name": "A", "version": "1.0.0", "api": "tartan:ext@0.2.0",
                "storage": {"scope": "repo"}
            });
            assert!(
                Manifest::parse(&serde_json::to_vec(&m).expect("json")).is_err(),
                "id {bad_id:?}"
            );
        }
        for bad_ver in [
            "",
            "1.0",
            "v1.0.0",
            "01.0.0",
            "1.0.0-",
            "1.0.0+",
            "1.0.0-01",
            "../1.0.0",
            "1.0.0/../../evil",
        ] {
            let m = serde_json::json!({
                "id": "a.b", "name": "A", "version": bad_ver, "api": "tartan:ext@0.2.0",
                "storage": {"scope": "repo"}
            });
            assert!(
                Manifest::parse(&serde_json::to_vec(&m).expect("json")).is_err(),
                "version {bad_ver:?}"
            );
        }
        for good_ver in [
            "0.1.0",
            "1.2.3-alpha.1",
            "1.2.3+build.45",
            "1.0.0-rc.1+sha.abc",
        ] {
            let m = serde_json::json!({
                "id": "a.b", "name": "A", "version": good_ver, "api": "tartan:ext@0.2.0",
                "storage": {"scope": "repo"}
            });
            assert!(
                Manifest::parse(&serde_json::to_vec(&m).expect("json")).is_ok(),
                "version {good_ver:?}"
            );
        }
    }

    #[test]
    fn enforces_publish_time_imports_subset_of_permissions() {
        let without_calls = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},"permissions":{}}"#,
        )
        .expect("valid");
        assert!(
            without_calls
                .check_imports(["tartan:ext/sql@0.2.0", "tartan:ext/host@0.2.0"])
                .is_ok()
        );
        assert!(
            without_calls
                .check_imports(["tartan:ext/calls@0.2.0"])
                .is_err()
        );
        assert!(
            without_calls
                .check_imports(["wasi:http/outgoing-handler@0.2.0"])
                .is_err()
        );

        let with_calls = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},"permissions":{"calls":{"b":["get"]}}}"#,
        )
        .expect("valid");
        assert!(
            with_calls
                .check_imports(["tartan:ext/sql@0.2.0", "tartan:ext/calls@0.2.0"])
                .is_ok()
        );
        assert!(with_calls.check_imports(["tartan:ext/git@0.2.0"]).is_err());

        let with_git = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},"permissions":{"git":["read","update"]}}"#,
        )
        .expect("valid");
        assert!(with_git.check_imports(["tartan:ext/git@0.2.0"]).is_ok());
        assert!(with_git.check_imports(["tartan:ext/builds@0.2.0"]).is_err());
        assert!(
            with_git
                .check_imports(["tartan:ext/statements@0.2.0"])
                .is_err()
        );
        let mut verified = with_git.clone();
        verified
            .permissions
            .statements
            .insert(StatementPermission::Verify);
        assert!(
            verified
                .check_imports(["tartan:ext/statements@0.2.0"])
                .is_ok()
        );

        let with_builds = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},"permissions":{"builds":["read","start"]}}"#,
        )
        .expect("valid");
        assert!(
            with_builds
                .check_imports(["tartan:ext/builds@0.2.0"])
                .is_ok()
        );
    }

    #[test]
    fn honors_manifest_limits_clamped_to_host_maxima() {
        let m = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},
                "limits":{"render_cpu_ms":100,"tool_cpu_ms":200,"memory_mb":32}}"#,
        )
        .expect("valid");
        let render = m.limits_for(CallEntry::Render);
        assert_eq!(render.fuel, 100 * CallLimits::FUEL_PER_CPU_MS);
        assert_eq!(render.memory_bytes, 32 << 20);
        assert_eq!(render.timeout, Duration::from_millis(1000));

        let tool = m.limits_for(CallEntry::Tool);
        assert_eq!(tool.fuel, 200 * CallLimits::FUEL_PER_CPU_MS);

        let excessive = Manifest::parse(
            br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{"scope":"repo"},
                "limits":{"render_cpu_ms":999999999,"memory_mb":4096,"timeout_ms":999999}}"#,
        )
        .expect("valid");
        let clamped = excessive.limits_for(CallEntry::Render);
        assert_eq!(clamped.fuel, CallLimits::MAX_FUEL);
        assert_eq!(clamped.memory_bytes, CallLimits::MAX_MEMORY_BYTES);
        assert_eq!(clamped.timeout, CallLimits::MAX_TIMEOUT);
    }

    #[test]
    fn digest_hashes_canonical_manifest_bytes() {
        let a = Manifest::parse(
            br#"{"version":"1.0.0","id":"a","name":"A","api":"tartan:ext@0.2.0","storage":{"scope":"repo"}}"#,
        )
        .expect("a");
        let b = Manifest::parse(
            br#"{"id": "a", "name": "A", "version": "1.0.0", "api": "tartan:ext@0.2.0", "storage": {"scope": "repo"}}"#,
        )
        .expect("b");
        assert_eq!(a.canonical_bytes(), b.canonical_bytes());
        let pa = ExtensionPackage {
            manifest: a,
            component: b"\0asm".to_vec(),
            migrations: Vec::new(),
        };
        let pb = ExtensionPackage {
            manifest: b,
            component: b"\0asm".to_vec(),
            migrations: Vec::new(),
        };
        assert_eq!(pa.digest(), pb.digest());
    }

    #[test]
    fn every_package_installs_on_repositories() {
        let org = br#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
            "storage":{"scope":"org"}}"#;
        let error = Manifest::parse(org).expect_err("org scope");
        assert!(error.to_string().contains("repo"), "{error}");
    }

    #[test]
    fn requires_names_other_extensions_once() {
        let manifest = |requires: &str| {
            format!(
                r#"{{"id":"kanban.tartan.rawkode.academy","name":"K","version":"1.0.0","api":"tartan:ext@0.2.0",
                "storage":{{"scope":"repo"}},"requires":{requires}}}"#
            )
        };
        let parsed = Manifest::parse(manifest(r#"["issues.tartan.rawkode.academy"]"#).as_bytes())
            .expect("valid");
        assert_eq!(parsed.requires, vec!["issues.tartan.rawkode.academy"]);
        for invalid in [
            r#"["kanban.tartan.rawkode.academy"]"#,
            r#"["issues.tartan.rawkode.academy","issues.tartan.rawkode.academy"]"#,
            r#"["Not An Id"]"#,
            r#""issues.tartan.rawkode.academy""#,
        ] {
            assert!(
                Manifest::parse(manifest(invalid).as_bytes()).is_err(),
                "{invalid}"
            );
        }
    }

    fn module(manifest: &str, extra: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
        let mut files: BTreeMap<String, Vec<u8>> = [
            ("tartan.json", manifest),
            ("component.wasm", "\0asm"),
            ("cue.mod/module.cue", "module: \"example.com/x@v0\""),
            ("x.cue", "package x"),
        ]
        .iter()
        .map(|(p, c)| ((*p).to_owned(), c.as_bytes().to_vec()))
        .collect();
        files.extend(
            extra
                .iter()
                .map(|(p, c)| ((*p).to_owned(), c.as_bytes().to_vec())),
        );
        files
    }

    #[test]
    fn reads_a_module_and_refuses_unlisted_or_missing_migrations() {
        let manifest = r#"{"id":"a","name":"A","version":"1.0.0","api":"tartan:ext@0.2.0",
            "storage":{"scope":"repo","migrations":["migrations/0001.sql","migrations/0002.sql"]}}"#;
        let both = [
            ("migrations/0002.sql", "two"),
            ("migrations/0001.sql", "one"),
        ];
        let package = ExtensionPackage::from_module_files(&module(manifest, &both)).expect("valid");
        let paths: Vec<&str> = package.migrations.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, vec!["migrations/0001.sql", "migrations/0002.sql"]);

        let missing = module(manifest, &both[..1]);
        assert!(ExtensionPackage::from_module_files(&missing).is_err());
        let extra = module(
            manifest,
            &[both[0], both[1], ("migrations/0003.sql", "three")],
        );
        assert!(ExtensionPackage::from_module_files(&extra).is_err());
    }
}
