//! The local working copy of every vault's config module.
//!
//! ```text
//! <root>/
//!   .dern/state.json         vault ref, pulled version and digest per directory
//!   personal/
//!     cue.mod/module.cue
//!     vault.cue
//!     types.cue
//!   api-prod/
//!     ...
//! ```
//!
//! Only config lives here: types, derived fields and `env` mappings. Item
//! values never touch the working copy. `pull` refuses to overwrite local
//! edits when the vault also changed remotely; `push` refuses to overwrite a
//! config someone else pushed since the last pull.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

use dern_core::encoding::{hex, sha256};
use dern_core::engine::Engine;
use dern_core::ports::{Clock, Network, TrustStore};
use dern_core::schema::{self, ConfigModule};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::core_types;

const RESERVED_ITEMS_FILE: &str = "zz_dern_items.cue";

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    vaults: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    vault: VaultRef,
    version: Option<u64>,
    digest: String,
}

/// What `pull` did for one vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullOutcome {
    /// New directory written.
    Created(String),
    /// Remote changes written.
    Updated(String),
    /// Nothing to do.
    Unchanged(String),
    /// Local edits kept; nothing new remotely.
    KeptLocal(String),
    /// Both sides changed; nothing written. Push or pull with force.
    Conflict(String),
    /// The vault could not be read.
    Failed(String, String),
}

/// What `push` did for one vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushOutcome {
    /// New config version written.
    Pushed(String, u64),
    /// No local changes.
    Unchanged(String),
    /// Refused, with the reason.
    Failed(String, String),
}

/// A working copy rooted at a directory.
#[derive(Debug, Clone)]
pub struct Workspace {
    root: PathBuf,
}

fn io(e: impl std::fmt::Display) -> Error {
    Error::port("workspace", e)
}

fn digest(module: &ConfigModule) -> String {
    hex(&sha256(
        &serde_json::to_vec(module).expect("maps serialize"),
    ))
}

fn sanitize_slug(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    let upper = stem.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Validates a single vault directory name in `.dern/state.json` before
/// passing it to `Path::join`.
fn validate_vault_dir(dir: &str) -> Result<()> {
    if dir.is_empty()
        || dir.len() > 255
        || dir == "."
        || dir == ".."
        || dir.starts_with('.')
        || dir.contains('/')
        || dir.contains('\\')
        || dir.contains(':')
        || dir.chars().any(|c| c.is_control() || c == '\0')
        || is_windows_reserved(dir)
    {
        return Err(Error::malformed(
            "workspace dir",
            format!("invalid vault directory key {dir:?}"),
        ));
    }
    Ok(())
}

/// Ensures `root` itself (if present) and every existing path component of
/// `rel` under `root` is NOT a symlink.
fn check_no_symlinks_under(root: &Path, rel: &Path) -> Result<()> {
    if let Ok(meta) = std::fs::symlink_metadata(root)
        && meta.file_type().is_symlink()
    {
        return Err(io(format!("refusing symlink at {}", root.display())));
    }
    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => cur.push(part),
            Component::CurDir => continue,
            _ => return Err(io(format!("unsafe path component in {}", rel.display()))),
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(io(format!("refusing symlink at {}", cur.display())));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

/// Creates `root` and every component of `rel` below `root` with `0o700` on
/// Unix, refusing any symlink along the way.
fn ensure_dirs_secure(root: &Path, rel: &Path) -> Result<()> {
    match std::fs::symlink_metadata(root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(io(format!(
                    "workspace root {} is not a real directory",
                    root.display()
                )));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            create_dir_0700(root)?;
        }
        Err(e) => return Err(io(e)),
    }

    let mut cur = root.to_path_buf();
    for comp in rel.components() {
        let Component::Normal(part) = comp else {
            return Err(io(format!("unsafe path component in {}", rel.display())));
        };
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(io(format!(
                        "refusing non-directory or symlink at {}",
                        cur.display()
                    )));
                }
                set_dir_0700(&cur)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                create_dir_0700(&cur)?;
            }
            Err(e) => return Err(io(e)),
        }
    }
    Ok(())
}

fn create_dir_0700(path: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path).map_err(io)?;
    set_dir_0700(path)
}

fn set_dir_0700(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
    }
    let _ = path;
    Ok(())
}

fn write_atomic_0600(path: &Path, contents: &[u8]) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io(format!("refusing symlink at {}", path.display())));
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let parent = path.parent().expect("target file has parent");
    let mut builder = tempfile::Builder::new();
    builder.prefix(".dern-tmp-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut tmp = builder.tempfile_in(parent).map_err(io)?;
    tmp.write_all(contents).map_err(io)?;
    tmp.as_file().sync_all().map_err(io)?;
    tmp.persist(path).map_err(|e| io(e.error))?;
    if let Ok(dir_file) = std::fs::File::open(parent) {
        let _ = dir_file.sync_all();
    }
    Ok(())
}

fn validate_module_filenames(module: &ConfigModule) -> Result<()> {
    schema::validate_module(module)?;
    let mut seen_lower = BTreeSet::new();
    for path in module.keys() {
        if path.eq_ignore_ascii_case(RESERVED_ITEMS_FILE) {
            return Err(Error::malformed(
                "config",
                format!("{RESERVED_ITEMS_FILE} is reserved"),
            ));
        }
        let lower = path.to_ascii_lowercase();
        if !seen_lower.insert(lower) {
            return Err(Error::malformed(
                "config",
                format!("case-insensitive path collision involving {path:?}"),
            ));
        }
    }
    Ok(())
}

fn is_dir_taken(
    candidate: &str,
    vault: &VaultRef,
    taken: &BTreeMap<String, Entry>,
    root: Option<&Path>,
) -> bool {
    if taken
        .iter()
        .any(|(k, e)| k.eq_ignore_ascii_case(candidate) && e.vault != *vault)
    {
        return true;
    }
    if let Some(root) = root {
        let path = root.join(candidate);
        if !matches!(
            std::fs::symlink_metadata(&path),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        ) {
            return true;
        }
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(candidate)
                {
                    return true;
                }
            }
        }
    }
    false
}

fn dir_name_with_root(
    name: &str,
    vault: &VaultRef,
    taken: &BTreeMap<String, Entry>,
    root: Option<&Path>,
) -> String {
    let mut base = sanitize_slug(name);
    if base.is_empty() || is_windows_reserved(&base) {
        base = "vault".into();
    }
    if !is_dir_taken(&base, vault, taken, root) {
        return base;
    }
    let skey = sanitize_slug(vault.skey());
    let first = if skey.is_empty() || is_windows_reserved(&skey) {
        format!("{base}-2")
    } else {
        format!("{base}-{skey}")
    };
    if !is_dir_taken(&first, vault, taken, root) {
        return first;
    }
    for n in 2usize.. {
        let cand = if skey.is_empty() || is_windows_reserved(&skey) {
            format!("{base}-{n}")
        } else {
            format!("{base}-{skey}-{n}")
        };
        if !is_dir_taken(&cand, vault, taken, root) {
            return cand;
        }
    }
    unreachable!("unbounded integer range always finds an unused suffix")
}

#[cfg(test)]
fn dir_name(name: &str, vault: &VaultRef, taken: &BTreeMap<String, Entry>) -> String {
    dir_name_with_root(name, vault, taken, None)
}

fn skeleton() -> ConfigModule {
    BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), core_types::module_file()),
        ("vault.cue".to_owned(), core_types::vault_file()),
    ])
}

impl Workspace {
    /// A working copy at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Its root directory.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn state_path(&self) -> PathBuf {
        self.root.join(".dern/state.json")
    }

    fn load_state(&self) -> Result<State> {
        check_no_symlinks_under(&self.root, Path::new(".dern/state.json"))?;
        let state: State = match std::fs::read(self.state_path()) {
            Ok(raw) => {
                serde_json::from_slice(&raw).map_err(|e| Error::malformed("workspace state", e))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(State::default()),
            Err(e) => return Err(io(e)),
        };
        let mut seen_lower = BTreeSet::new();
        for dir in state.vaults.keys() {
            validate_vault_dir(dir)?;
            if !seen_lower.insert(dir.to_ascii_lowercase()) {
                return Err(Error::malformed(
                    "workspace state",
                    format!("case-insensitive duplicate directory key {dir:?}"),
                ));
            }
        }
        Ok(state)
    }

    fn save_state(&self, state: &State) -> Result<()> {
        for dir in state.vaults.keys() {
            validate_vault_dir(dir)?;
        }
        check_no_symlinks_under(&self.root, Path::new(".dern/state.json"))?;
        ensure_dirs_secure(&self.root, Path::new(".dern"))?;
        let bytes = serde_json::to_vec_pretty(state).expect("serializes");
        write_atomic_0600(&self.state_path(), &bytes)
    }

    /// Reads a vault directory as a module: `cue.mod/module.cue` and `*.cue`
    /// files, nothing else. Rejects symlinks, non-UTF-8 files, I/O errors,
    /// reserved names, and case-insensitive filename collisions.
    pub fn read_module(&self, dir: &str) -> Result<ConfigModule> {
        validate_vault_dir(dir)?;
        check_no_symlinks_under(&self.root, Path::new(dir))?;
        let base = self.root.join(dir);
        let mut module = ConfigModule::new();
        let mut seen_lower = BTreeSet::new();
        let mut stack = vec![base.clone()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).map_err(io)? {
                let entry = entry.map_err(io)?;
                let path = entry.path();
                let rel = path
                    .strip_prefix(&base)
                    .map_err(io)?
                    .to_string_lossy()
                    .replace('\\', "/");
                let ft = entry.file_type().map_err(io)?;
                if ft.is_symlink() {
                    return Err(io(format!("refusing symlink at {}", path.display())));
                }
                if ft.is_dir() {
                    if !rel.split('/').any(|p| p.starts_with('.')) {
                        stack.push(path);
                    }
                    continue;
                }
                if rel.eq_ignore_ascii_case(RESERVED_ITEMS_FILE) {
                    return Err(Error::malformed(
                        "config",
                        format!("{RESERVED_ITEMS_FILE} is reserved (found {rel:?})"),
                    ));
                }
                if rel.eq_ignore_ascii_case("cue.mod/module.cue") && rel != "cue.mod/module.cue" {
                    return Err(Error::malformed(
                        "config",
                        format!("non-canonical cue.mod/module.cue path {rel:?}"),
                    ));
                }
                let lower = rel.to_ascii_lowercase();
                if Path::new(&rel)
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("cue"))
                    && !seen_lower.insert(lower)
                {
                    return Err(Error::malformed(
                        "config",
                        format!("case-insensitive filename collision at {rel:?}"),
                    ));
                }
                if schema::validate_module_path(&rel).is_ok() {
                    module.insert(rel, std::fs::read_to_string(&path).map_err(io)?);
                }
            }
        }
        Ok(module)
    }

    fn write_module(
        &self,
        dir: &str,
        old: Option<&ConfigModule>,
        module: &ConfigModule,
    ) -> Result<()> {
        validate_vault_dir(dir)?;
        validate_module_filenames(module)?;
        check_no_symlinks_under(&self.root, Path::new(dir))?;
        ensure_dirs_secure(&self.root, Path::new(dir))?;
        let base = self.root.join(dir);
        if let Some(old) = old {
            for path in old.keys().filter(|p| !module.contains_key(*p)) {
                check_no_symlinks_under(&base, Path::new(path))?;
                match std::fs::remove_file(base.join(path)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(io(e)),
                }
            }
        }
        for (path, contents) in module {
            let rel = Path::new(path);
            check_no_symlinks_under(&base, rel)?;
            if let Some(parent) = rel.parent()
                && !parent.as_os_str().is_empty()
            {
                ensure_dirs_secure(&base, parent)?;
            }
            write_atomic_0600(&base.join(rel), contents.as_bytes())?;
        }
        Ok(())
    }

    /// Fetches every vault's config into the working copy. With `force`,
    /// remote config overwrites local edits.
    pub async fn pull<N: Network, T: TrustStore, C: Clock>(
        &self,
        engine: &Engine<N, T, C>,
        force: bool,
    ) -> Result<Vec<PullOutcome>> {
        let mut state = self.load_state()?;
        let mut out = Vec::new();
        for vault in engine.list_vaults().await? {
            let view = match engine.open_vault(&vault).await {
                Ok(v) => v,
                Err(e) => {
                    out.push(PullOutcome::Failed(vault.to_string(), e.to_string()));
                    continue;
                }
            };
            let existing = state
                .vaults
                .iter()
                .find(|(_, e)| e.vault == vault)
                .map(|(d, e)| (d.clone(), e.clone()));
            let remote = Engine::<N, T, C>::config_of(&view);
            let (module, version) =
                remote.map_or_else(|| (skeleton(), None), |c| (c.module, Some(c.version)));
            let new_entry = Entry {
                vault: vault.clone(),
                version,
                digest: digest(&module),
            };
            let Some((dir, entry)) = existing else {
                let dir = dir_name_with_root(&view.name, &vault, &state.vaults, Some(&self.root));
                self.write_module(&dir, None, &module)?;
                state.vaults.insert(dir.clone(), new_entry);
                out.push(PullOutcome::Created(dir));
                continue;
            };
            let local = self.read_module(&dir)?;
            let local_modified = digest(&local) != entry.digest;
            let remote_changed = version != entry.version;
            let outcome = match (local_modified, remote_changed) {
                (false, false) => PullOutcome::Unchanged(dir.clone()),
                (true, false) => PullOutcome::KeptLocal(dir.clone()),
                (true, true) if !force => PullOutcome::Conflict(dir.clone()),
                _ => {
                    self.write_module(&dir, Some(&local), &module)?;
                    state.vaults.insert(dir.clone(), new_entry);
                    PullOutcome::Updated(dir.clone())
                }
            };
            out.push(outcome);
        }
        self.save_state(&state)?;
        Ok(out)
    }

    /// Uploads every locally edited vault config. Each push is validated
    /// against the vault's existing items before it is written.
    pub async fn push<N: Network, T: TrustStore, C: Clock>(
        &self,
        engine: &Engine<N, T, C>,
    ) -> Result<Vec<PushOutcome>> {
        let mut state = self.load_state()?;
        let mut out = Vec::new();
        let dirs: Vec<String> = state.vaults.keys().cloned().collect();
        for dir in dirs {
            let entry = state.vaults[&dir].clone();
            let module = match self.read_module(&dir) {
                Ok(m) => m,
                Err(e) => {
                    out.push(PushOutcome::Failed(dir, e.to_string()));
                    continue;
                }
            };
            let d = digest(&module);
            if d == entry.digest {
                out.push(PushOutcome::Unchanged(dir));
                continue;
            }
            match engine.put_config(&entry.vault, module, entry.version).await {
                Ok(version) => {
                    state.vaults.insert(
                        dir.clone(),
                        Entry {
                            vault: entry.vault,
                            version: Some(version),
                            digest: d,
                        },
                    );
                    out.push(PushOutcome::Pushed(dir, version));
                }
                Err(e) => out.push(PushOutcome::Failed(dir, e.to_string())),
            }
        }
        self.save_state(&state)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, ..Default::default() })]

        /// Vault names come from other people: whatever they are, the
        /// directory is one safe path component.
        #[test]
        fn directory_names_are_always_safe(
            name in ".*",
            skey in "[a-zA-Z0-9._-]{1,13}".prop_filter("valid skey", |s| s != "." && !s.contains("..")),
        ) {
            let v = VaultRef::parse(&format!("at:space/did:plc:a/academy.rawkode.dern.vault/{skey}")).unwrap();
            let taken = BTreeMap::from([(
                dir_name(&name, &v, &BTreeMap::new()),
                Entry {
                    vault: VaultRef::parse("at:space/did:plc:b/academy.rawkode.dern.vault/x").unwrap(),
                    version: None,
                    digest: String::new(),
                },
            )]);
            for d in [dir_name(&name, &v, &BTreeMap::new()), dir_name(&name, &v, &taken)] {
                prop_assert!(!d.is_empty());
                prop_assert!(d.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{}", d);
                prop_assert!(!d.starts_with('-'));
                prop_assert!(validate_vault_dir(&d).is_ok());
            }
        }
    }

    #[test]
    fn directory_names_are_safe_and_unique_even_on_second_collision() {
        let v1 = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/one").unwrap();
        let v2 = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/Two_2").unwrap();
        let v3 = VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/two-2").unwrap();
        let mut taken = BTreeMap::new();
        assert_eq!(dir_name("API / Prod!", &v1, &taken), "api-prod");
        assert_eq!(dir_name("../..", &v1, &taken), "vault");
        assert_eq!(dir_name("CON", &v1, &taken), "vault");
        taken.insert(
            "api-prod".to_owned(),
            Entry {
                vault: v1,
                version: None,
                digest: String::new(),
            },
        );
        let d2 = dir_name("api-prod", &v2, &taken);
        assert_eq!(d2, "api-prod-two-2");
        taken.insert(
            d2,
            Entry {
                vault: v2,
                version: None,
                digest: String::new(),
            },
        );
        let d3 = dir_name("api-prod", &v3, &taken);
        assert_eq!(d3, "api-prod-two-2-2");
    }

    #[test]
    fn state_dir_keys_are_validated_before_path_join() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path());
        std::fs::create_dir_all(dir.path().join(".dern")).unwrap();
        for bad in ["../escape", "/abs", ".dern", "a/b", "CON", "a\\b", "."] {
            let state = serde_json::json!({
                "vaults": {
                    bad: {
                        "vault": "at:space/did:plc:a/academy.rawkode.dern.vault/one",
                        "version": null,
                        "digest": "abc"
                    }
                }
            });
            std::fs::write(
                dir.path().join(".dern/state.json"),
                serde_json::to_vec(&state).unwrap(),
            )
            .unwrap();
            assert!(ws.load_state().is_err(), "{bad}");
            assert!(ws.read_module(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_case_insensitive_collisions_and_bad_utf8() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace::new(dir.path());
        let mut m = skeleton();
        m.insert("Vault.cue".into(), "package vault\n".into());
        assert!(ws.write_module("personal", None, &m).is_err());

        let mut ok_m = skeleton();
        ws.write_module("personal", None, &ok_m).unwrap();
        std::fs::write(
            dir.path().join("personal/ZZ_DERN_ITEMS.cue"),
            "package vault\n",
        )
        .unwrap();
        assert!(ws.read_module("personal").is_err());
        std::fs::remove_file(dir.path().join("personal/ZZ_DERN_ITEMS.cue")).unwrap();

        // Non-UTF-8 file must surface an error.
        std::fs::write(dir.path().join("personal/bad.cue"), [0xff, 0xfe, 0xfd]).unwrap();
        assert!(ws.read_module("personal").is_err());

        // Valid write preserves 0o700 dirs and 0o600 files on Unix.
        ok_m.insert("extra.cue".into(), "package vault\n".into());
        std::fs::remove_file(dir.path().join("personal/bad.cue")).unwrap();
        ws.write_module("personal", None, &ok_m).unwrap();
        ws.save_state(&State::default()).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let d_mode = std::fs::metadata(dir.path().join("personal"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(d_mode, 0o700);
            let f_mode = std::fs::metadata(dir.path().join("personal/vault.cue"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(f_mode, 0o600);
            let s_dir_mode = std::fs::metadata(dir.path().join(".dern"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(s_dir_mode, 0o700);
            let s_file_mode = std::fs::metadata(dir.path().join(".dern/state.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(s_file_mode, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_on_read_and_write() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.cue"), "package vault\n").unwrap();

        let ws = Workspace::new(dir.path());
        ws.write_module("personal", None, &skeleton()).unwrap();

        std::os::unix::fs::symlink(
            outside.path().join("secret.cue"),
            dir.path().join("personal/link.cue"),
        )
        .unwrap();
        assert!(ws.read_module("personal").is_err());
        std::fs::remove_file(dir.path().join("personal/link.cue")).unwrap();

        // Symlink at target file on write must be refused.
        std::os::unix::fs::symlink(
            outside.path().join("secret.cue"),
            dir.path().join("personal/extra.cue"),
        )
        .unwrap();
        let mut m = skeleton();
        m.insert("extra.cue".into(), "package vault\n".into());
        assert!(ws.write_module("personal", None, &m).is_err());

        // Symlinked vault dir must be refused.
        std::os::unix::fs::symlink(outside.path(), dir.path().join("symvault")).unwrap();
        assert!(ws.read_module("symvault").is_err());
        assert!(ws.write_module("symvault", None, &skeleton()).is_err());
    }
}
