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

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dern_core::encoding::{hex, sha256};
use dern_core::engine::Engine;
use dern_core::ports::{Clock, Network, TrustStore};
use dern_core::schema::{self, ConfigModule};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::core_types;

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

fn dir_name(name: &str, vault: &VaultRef, taken: &BTreeMap<String, Entry>) -> String {
    let mut base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if base.is_empty() {
        base = "vault".into();
    }
    if taken.get(&base).is_some_and(|e| e.vault != *vault) {
        base = format!("{base}-{}", vault.skey());
    }
    base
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
        match std::fs::read(self.state_path()) {
            Ok(raw) => {
                serde_json::from_slice(&raw).map_err(|e| Error::malformed("workspace state", e))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(io(e)),
        }
    }

    fn save_state(&self, state: &State) -> Result<()> {
        let path = self.state_path();
        std::fs::create_dir_all(path.parent().expect("has parent")).map_err(io)?;
        std::fs::write(&path, serde_json::to_vec_pretty(state).expect("serializes")).map_err(io)
    }

    /// Reads a vault directory as a module: `cue.mod/module.cue` and `*.cue`
    /// files, nothing else.
    pub fn read_module(&self, dir: &str) -> Result<ConfigModule> {
        let base = self.root.join(dir);
        let mut module = ConfigModule::new();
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
                    continue;
                }
                if ft.is_dir() {
                    if !rel.split('/').any(|p| p.starts_with('.')) {
                        stack.push(path);
                    }
                } else if schema::validate_module_path(&rel).is_ok() {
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
        schema::validate_module(module)?;
        let base = self.root.join(dir);
        if let Some(old) = old {
            for path in old.keys().filter(|p| !module.contains_key(*p)) {
                let _ = std::fs::remove_file(base.join(path));
            }
        }
        for (path, contents) in module {
            let file = base.join(path);
            std::fs::create_dir_all(file.parent().expect("has parent")).map_err(io)?;
            std::fs::write(&file, contents).map_err(io)?;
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
                let dir = dir_name(&view.name, &vault, &state.vaults);
                self.write_module(&dir, None, &module)?;
                state.vaults.insert(dir.clone(), new_entry);
                out.push(PullOutcome::Created(dir));
                continue;
            };
            let local = self.read_module(&dir).unwrap_or_default();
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
        /// Vault names come from other people: whatever they are, the
        /// directory is one safe path component.
        #[test]
        fn directory_names_are_always_safe(name in ".*", skey in "[a-z0-9]{1,13}") {
            let v = VaultRef::parse(&format!("at:space/did:a/rawkode.academy.dern.vault/{skey}")).unwrap();
            let taken = BTreeMap::from([(
                dir_name(&name, &v, &BTreeMap::new()),
                Entry { vault: VaultRef::parse("at:space/did:b/rawkode.academy.dern.vault/x").unwrap(), version: None, digest: String::new() },
            )]);
            for d in [dir_name(&name, &v, &BTreeMap::new()), dir_name(&name, &v, &taken)] {
                prop_assert!(!d.is_empty());
                prop_assert!(d.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{}", d);
                prop_assert!(!d.starts_with('-'));
            }
        }
    }

    #[test]
    fn directory_names_are_safe_and_unique() {
        let v1 = VaultRef::parse("at:space/did:a/rawkode.academy.dern.vault/one").unwrap();
        let v2 = VaultRef::parse("at:space/did:a/rawkode.academy.dern.vault/two").unwrap();
        let mut taken = BTreeMap::new();
        assert_eq!(dir_name("API / Prod!", &v1, &taken), "api-prod");
        assert_eq!(dir_name("../..", &v1, &taken), "vault");
        taken.insert(
            "api-prod".to_owned(),
            Entry {
                vault: v1,
                version: None,
                digest: String::new(),
            },
        );
        assert_eq!(dir_name("api-prod", &v2, &taken), "api-prod-two");
    }
}
