//! `dern machine ...`: keys and sealed bundles for workloads.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_core::bundle::{
    self, Bundle, DEFAULT_TTL, MachinePublic, ReplayGuard, SignedCrl, TrustAnchor,
};
use dern_core::encoding::{b64, unb64};
use dern_core::keys::{DeviceId, DeviceKeys};
use dern_core::ports::{Clock as _, SystemClock};
use dern_core::vault::VaultRef;
use zeroize::Zeroizing;

use crate::commands::item::spawn_env;
use crate::context::{Ctx, parse_duration, print_warnings, resolve_vault};

/// Machine subcommands.
#[derive(Subcommand)]
pub enum MachineCommand {
    /// Generate a machine key file and print its public key.
    Keygen {
        /// Where to write the private key (mode 0600).
        #[arg(long)]
        out: PathBuf,
    },
    /// Seal a vault's `env` items for one machine.
    Bundle {
        /// Vault name or reference.
        vault: String,
        /// The machine's `dern-machine:` public key.
        #[arg(long)]
        to: String,
        /// Lifetime (`90s`, `30m`, `12h`, up to `7d`). A short lifetime
        /// limits replay of old bundles; only a CRL stops a revoked device
        /// from issuing new ones.
        #[arg(long)]
        ttl: Option<String>,
        /// Output file.
        #[arg(long)]
        out: PathBuf,
    },
    /// Issue a short-lived revocation list (CRL) for offline machines,
    /// signed by the account root key after verifying a recovery credential.
    Crl {
        /// Lifetime (`90s`, `30m`, `12h`, up to `7d`).
        #[arg(long)]
        ttl: Option<String>,
        /// Output CRL JSON file.
        #[arg(long)]
        out: PathBuf,
    },
    /// On the machine: open a bundle and run a command with its variables.
    Run {
        /// Machine private key file.
        #[arg(long, env = "DERN_MACHINE_KEY")]
        key: PathBuf,
        /// Bundle file.
        #[arg(long, env = "DERN_BUNDLE")]
        bundle: PathBuf,
        /// Accepted issuer, `<did>#<fingerprint>` from `dern anchor`.
        #[arg(long, env = "DERN_TRUST_ANCHOR")]
        trust: String,
        /// Signed revocation list JSON file from `dern machine crl`.
        /// Required unless `--no-revocation-check` is given: without it,
        /// nothing stops a revoked device from issuing new bundles.
        #[arg(long, env = "DERN_CRL")]
        crl: Option<PathBuf>,
        /// Run without a revocation list. Revocations from lists applied
        /// on earlier runs still hold.
        #[arg(long, conflicts_with = "crl")]
        no_revocation_check: bool,
        /// Optional issuer device ID allowlist (repeatable).
        #[arg(long = "allow-issuer")]
        allowed_issuers: Vec<String>,
        /// Expected vault reference (`at:space/...`) to pin on the first run
        /// and enforce on every run.
        #[arg(long, env = "DERN_MACHINE_VAULT")]
        vault: Option<String>,
        /// Replay state: the vault this machine is bound to and the newest
        /// bundle applied. Defaults to the key file with `.state` appended.
        #[arg(long, env = "DERN_MACHINE_STATE")]
        state: Option<PathBuf>,
        /// Start the command with only the bundle's variables and `PATH`,
        /// not the rest of this process's environment.
        #[arg(long)]
        clean: bool,
        /// Command and arguments.
        #[arg(trailing_var_arg = true, required = true)]
        command: Vec<String>,
    },
}

fn check_private_key_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let meta = std::fs::symlink_metadata(path)
            .with_context(|| format!("checking {}", path.display()))?;
        if meta.file_type().is_symlink() {
            bail!("refusing symlink for machine key {}", path.display());
        }
        if !meta.is_file() {
            bail!("machine key {} is not a regular file", path.display());
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o177 != 0 {
            bail!(
                "machine key {} has overly permissive mode {mode:04o}; expected 0600",
                path.display()
            );
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn read_key(path: &Path) -> Result<DeviceKeys> {
    check_private_key_permissions(path)?;
    let raw = Zeroizing::new(
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?,
    );
    let bytes = Zeroizing::new(unb64(raw.trim())?);
    Ok(DeviceKeys::import(&bytes)?)
}

fn lock_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_owned();
    os.push(".lock");
    PathBuf::from(os)
}

fn ensure_state_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .with_context(|| format!("creating {}", dir.display()))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    Ok(())
}

fn open_state_lock(state: &Path) -> Result<fd_lock::RwLock<std::fs::File>> {
    if let Some(parent) = state.parent().filter(|p| !p.as_os_str().is_empty()) {
        ensure_state_dir(parent)?;
    }
    let lock = lock_path(state);
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true).write(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let file = opts
        .open(&lock)
        .with_context(|| format!("opening {}", lock.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("setting permissions on {}", lock.display()))?;
    }
    Ok(fd_lock::RwLock::new(file))
}

fn write_state_atomic(state: &Path, next: &ReplayGuard) -> Result<()> {
    let dir = state
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(".state.").suffix(".tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        builder.permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut tmp = builder
        .tempfile_in(dir)
        .with_context(|| format!("creating temporary state file in {}", dir.display()))?;
    let bytes = serde_json::to_vec(next)?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(state).map_err(|e| {
        anyhow::Error::new(e.error).context(format!("updating {}", state.display()))
    })?;
    #[cfg(unix)]
    {
        if let Ok(dir_file) = std::fs::File::open(dir) {
            let _ = dir_file.sync_all();
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn open_bundle_locked(
    keys: &DeviceKeys,
    bundle: &Bundle,
    trust: &TrustAnchor,
    crl: Option<&SignedCrl>,
    allowed_issuers: Option<&BTreeSet<DeviceId>>,
    expected_vault: Option<&VaultRef>,
    state: &Path,
    now: u64,
) -> Result<std::collections::BTreeMap<String, String>> {
    let mut lock = open_state_lock(state)?;
    let _guard = lock
        .write()
        .with_context(|| format!("locking {}", state.display()))?;
    let mut guard: ReplayGuard = match std::fs::read(state) {
        Ok(raw) => {
            serde_json::from_slice(&raw).with_context(|| format!("reading {}", state.display()))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => ReplayGuard::default(),
        Err(e) => return Err(e).with_context(|| format!("reading {}", state.display())),
    };
    if let Some(crl) = crl {
        // Remember the list's revocations even if the bundle is then refused,
        // so a later run cannot be handed an older or self-serving list.
        let applied = bundle::apply_crl(crl, trust, &guard, now)?;
        if applied != guard {
            write_state_atomic(state, &applied)?;
            guard = applied;
        }
    }
    let mut check_guard = guard.clone();
    if let Some(expected) = expected_vault {
        if let Some(existing) = &guard.vault
            && existing != expected.as_str()
        {
            bail!("machine state is bound to {existing}, not {expected}");
        }
        check_guard.vault = Some(expected.as_str().to_owned());
    }
    let (env, next) =
        bundle::open_with_crl(bundle, keys, trust, &check_guard, crl, allowed_issuers, now)?;
    if next != guard {
        write_state_atomic(state, &next)?;
    }
    Ok(env)
}

/// Reads the revocation list for `machine run`. Without one, nothing stops a
/// revoked device from issuing new bundles, so it is required unless the
/// operator opts out with `--no-revocation-check`.
fn read_crl(path: Option<&Path>, no_revocation_check: bool) -> Result<Option<SignedCrl>> {
    let Some(path) = path else {
        if no_revocation_check {
            return Ok(None);
        }
        bail!(
            "no revocation list: pass --crl (or DERN_CRL) with a fresh list from \
             `dern machine crl`, or --no-revocation-check to run without one"
        );
    };
    let raw = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let crl =
        serde_json::from_slice(&raw).with_context(|| format!("parsing {}", path.display()))?;
    Ok(Some(crl))
}

/// Runs a machine subcommand.
pub async fn run(ctx: Ctx, cmd: MachineCommand) -> Result<i32> {
    match cmd {
        MachineCommand::Keygen { out } => {
            drop(ctx);
            let keys = DeviceKeys::generate();
            let encoded = Zeroizing::new(b64(&keys.export()));
            write_private(&out, encoded.as_bytes())
                .with_context(|| format!("creating {}", out.display()))?;
            drop(encoded);
            println!("{}", MachinePublic::of(&keys).encode());
        }
        MachineCommand::Bundle {
            vault,
            to,
            ttl,
            out,
        } => {
            let (engine, contents) = ctx.engine().await?;
            drop(ctx);
            let ttl = ttl.map_or(Ok(DEFAULT_TTL), |t| parse_duration(&t))?;
            let vault = resolve_vault(&engine, &vault).await?;
            let b = engine
                .seal_bundle(&vault, &MachinePublic::decode(&to)?, ttl)
                .await?;
            if let Some(view) = engine.open_cached(&vault).await? {
                print_warnings(&view.warnings);
            }
            drop(contents);
            drop(engine);
            std::fs::write(&out, serde_json::to_vec_pretty(&b)?)?;
            println!("Wrote {} (expires in {ttl}s).", out.display());
        }
        MachineCommand::Crl { ttl, out } => {
            let (engine, contents) = ctx.engine().await?;
            drop(ctx);
            let ttl = ttl.map_or(Ok(DEFAULT_TTL), |t| parse_duration(&t))?;
            let account = crate::security_key::authorise(&engine).await?;
            let crl = engine.issue_crl(&account, ttl).await?;
            drop(account);
            drop(contents);
            drop(engine);
            std::fs::write(&out, serde_json::to_vec_pretty(&crl)?)?;
            println!("Wrote {} (expires in {ttl}s).", out.display());
        }
        MachineCommand::Run {
            key,
            bundle: path,
            trust,
            crl,
            no_revocation_check,
            allowed_issuers,
            vault,
            state,
            clean,
            command,
        } => {
            drop(ctx);
            let parsed_crl = read_crl(crl.as_deref(), no_revocation_check)?;
            let keys = read_key(&key)?;
            let state = state.unwrap_or_else(|| {
                let mut p = key.clone().into_os_string();
                p.push(".state");
                PathBuf::from(p)
            });
            let expected_vault = vault.as_deref().map(VaultRef::parse).transpose()?;
            let raw_bundle =
                std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let b: Bundle = serde_json::from_slice(&raw_bundle)
                .with_context(|| format!("parsing {}", path.display()))?;
            drop(raw_bundle);
            let allowed: Option<BTreeSet<DeviceId>> = if allowed_issuers.is_empty() {
                None
            } else {
                Some(allowed_issuers.into_iter().map(DeviceId).collect())
            };
            let trust = TrustAnchor::parse(&trust)?;
            let env = open_bundle_locked(
                &keys,
                &b,
                &trust,
                parsed_crl.as_ref(),
                allowed.as_ref(),
                expected_vault.as_ref(),
                &state,
                SystemClock.now(),
            )?;
            drop(b);
            drop(keys);
            return spawn_env(env, clean, &command);
        }
    }
    Ok(0)
}

/// Creates `path` for a secret: refuses to overwrite, and on Unix is
/// readable by the owner only from the moment it exists.
fn write_private(path: &PathBuf, contents: &[u8]) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(contents)?;
    f.sync_all()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::bundle::{MachinePublic, ReplayGuard, SealBundle, TrustAnchor, seal};
    use dern_core::cert;
    use dern_core::encoding::b64;
    use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind, LocalIdentity};
    use dern_core::vault::VaultRef;

    use super::{open_bundle_locked, read_crl, read_key, write_private};

    #[test]
    fn run_requires_a_revocation_list_unless_opted_out() {
        assert!(read_crl(None, false).is_err());
        assert!(read_crl(None, true).unwrap().is_none());
    }

    #[test]
    fn private_files_are_new_and_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        write_private(&path, b"x").unwrap();
        assert!(write_private(&path, b"y").is_err(), "never overwrites");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn read_key_enforces_owner_only_permissions_and_rejects_symlinks() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let keys = DeviceKeys::generate();
        let path = dir.path().join("machine.key");
        write_private(&path, b64(&keys.export()).as_bytes()).unwrap();
        assert_eq!(read_key(&path).unwrap().id(), keys.id());

        for bad_mode in [0o644, 0o640, 0o604, 0o700] {
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(bad_mode)).unwrap();
            assert!(
                read_key(&path).is_err(),
                "mode {bad_mode:04o} must be rejected"
            );
        }

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = dir.path().join("machine.link");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_key(&link).is_err(), "symlink must be rejected");
    }

    struct TestIssuer {
        did: &'static str,
        account: AccountKeys,
        root: dern_core::records::RootRecord,
        cert: dern_core::records::DeviceRecord,
        issuer: LocalIdentity,
        anchor: TrustAnchor,
    }

    impl TestIssuer {
        fn new() -> Self {
            let account = AccountKeys::generate();
            let issuer_keys = DeviceKeys::generate();
            let did = "did:plc:alice1234567890abcdef12";
            let root = cert::sign_root(did, &account, 1);
            let cert = cert::certify_device(
                did,
                account.root(),
                &issuer_keys.public(),
                "laptop",
                DeviceKind::Full,
                1,
            )
            .unwrap();
            let issuer = LocalIdentity {
                did: did.into(),
                device: issuer_keys,
                kind: DeviceKind::Full,
                name: "laptop".into(),
                account: None,
            };
            let anchor = TrustAnchor::for_root(did, root.root_key.as_slice());
            Self {
                did,
                account,
                root,
                cert,
                issuer,
                anchor,
            }
        }

        fn seal(
            &self,
            vault: &VaultRef,
            epoch: u64,
            now: u64,
            recipient: &MachinePublic,
            key: &str,
            val: &str,
        ) -> dern_core::bundle::Bundle {
            seal(&SealBundle {
                vault: vault.as_str(),
                epoch,
                env: &BTreeMap::from([(key.into(), val.into())]),
                issuer: &self.issuer,
                issuer_root: &self.root,
                issuer_device: &self.cert,
                issuer_chain: &[],
                recipient,
                now,
                ttl: 60,
            })
            .unwrap()
        }
    }

    #[test]
    fn open_bundle_locked_enforces_vault_pinning_and_atomic_replay_state() {
        let dir = tempfile::tempdir().unwrap();
        let ti = TestIssuer::new();
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::of(&machine);
        let vault_a = VaultRef::parse(&format!(
            "at:space/{}/academy.rawkode.dern.vault/prod",
            ti.did
        ))
        .unwrap();
        let vault_b = VaultRef::parse(&format!(
            "at:space/{}/academy.rawkode.dern.vault/dev",
            ti.did
        ))
        .unwrap();

        let bundle_b = ti.seal(&vault_b, 1, 100, &recipient, "APP_ENV", "dev");
        let state = dir.path().join("machine.key.state");
        assert!(
            open_bundle_locked(
                &machine,
                &bundle_b,
                &ti.anchor,
                None,
                None,
                Some(&vault_a),
                &state,
                110
            )
            .is_err()
        );
        assert!(!state.exists(), "failed open must not create state");

        let bundle_a1 = ti.seal(&vault_a, 1, 100, &recipient, "API_KEY", "v1");
        let env = open_bundle_locked(
            &machine,
            &bundle_a1,
            &ti.anchor,
            None,
            None,
            Some(&vault_a),
            &state,
            110,
        )
        .unwrap();
        assert_eq!(env["API_KEY"], "v1");

        let saved: ReplayGuard = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        assert_eq!(saved.vault.as_deref(), Some(vault_a.as_str()));
        assert_eq!(saved.epoch, 1);
        assert_eq!(saved.digest, Some(bundle_a1.digest()));

        let bundle_a1_swap = ti.seal(&vault_a, 1, 100, &recipient, "API_KEY", "swapped");
        assert!(
            open_bundle_locked(
                &machine,
                &bundle_a1_swap,
                &ti.anchor,
                None,
                None,
                Some(&vault_a),
                &state,
                110
            )
            .is_err()
        );

        let bundle_a2 = ti.seal(&vault_a, 2, 101, &recipient, "API_KEY", "v2");
        let bundle_a3 = ti.seal(&vault_a, 3, 102, &recipient, "API_KEY", "v3");
        std::thread::scope(|scope| {
            let h1 = scope.spawn(|| {
                let _ = open_bundle_locked(
                    &machine,
                    &bundle_a2,
                    &ti.anchor,
                    None,
                    None,
                    Some(&vault_a),
                    &state,
                    110,
                );
            });
            let h2 = scope.spawn(|| {
                open_bundle_locked(
                    &machine,
                    &bundle_a3,
                    &ti.anchor,
                    None,
                    None,
                    Some(&vault_a),
                    &state,
                    110,
                )
            });
            h1.join().unwrap();
            assert_eq!(h2.join().unwrap().unwrap()["API_KEY"], "v3");
        });
        let final_guard: ReplayGuard =
            serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        assert_eq!(final_guard.epoch, 3);
    }

    #[test]
    fn open_bundle_locked_enforces_crl_and_issuer_allowlist() {
        use dern_core::bundle::{IssueCrl, issue_crl};
        use dern_core::keys::DeviceId;
        use std::collections::BTreeSet;

        let dir = tempfile::tempdir().unwrap();
        let ti = TestIssuer::new();
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::of(&machine);
        let vault = VaultRef::parse(&format!(
            "at:space/{}/academy.rawkode.dern.vault/prod",
            ti.did
        ))
        .unwrap();
        let bundle = ti.seal(&vault, 1, 100, &recipient, "API_KEY", "v1");
        let state = dir.path().join("machine.key.state");

        // Issuer allowlist excluding issuer must refuse.
        let other = BTreeSet::from([DeviceId("other-device".into())]);
        assert!(
            open_bundle_locked(
                &machine,
                &bundle,
                &ti.anchor,
                None,
                Some(&other),
                Some(&vault),
                &state,
                110
            )
            .is_err()
        );

        // CRL revoking issuer must refuse.
        let crl = issue_crl(&IssueCrl {
            issuer_did: ti.did,
            issuer_root: &ti.root,
            revoked: &BTreeSet::from([ti.issuer.device.id()]),
            root: ti.account.root(),
            now: 105,
            ttl: 60,
        })
        .unwrap();
        assert!(
            open_bundle_locked(
                &machine,
                &bundle,
                &ti.anchor,
                Some(&crl),
                None,
                Some(&vault),
                &state,
                110
            )
            .is_err()
        );

        // The refused run still remembered the revocation, so a later run
        // without a list, or with an older one, still refuses the issuer.
        let saved: ReplayGuard = serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
        assert!(saved.revoked.contains(&ti.issuer.device.id()));
        assert_eq!(saved.crl_issued_at, 105);
        assert!(
            open_bundle_locked(
                &machine,
                &bundle,
                &ti.anchor,
                None,
                None,
                Some(&vault),
                &state,
                110
            )
            .is_err()
        );
        let older = issue_crl(&IssueCrl {
            issuer_did: ti.did,
            issuer_root: &ti.root,
            revoked: &BTreeSet::new(),
            root: ti.account.root(),
            now: 100,
            ttl: 60,
        })
        .unwrap();
        assert!(
            open_bundle_locked(
                &machine,
                &bundle,
                &ti.anchor,
                Some(&older),
                None,
                Some(&vault),
                &state,
                110
            )
            .is_err()
        );
    }
}
