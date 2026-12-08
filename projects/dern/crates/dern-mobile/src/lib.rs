//! Dern for mobile apps.
//!
//! [`DernClient`] is what the Android app calls, through bindings that `UniFFI`
//! generates. It does what the CLI does for a device that joins an existing
//! account: sign in with OAuth, enrol by pairing with an enrolled device or
//! by entering the recovery kit, then read vaults and items. It can also add
//! other devices, vouching for them itself.
//!
//! Items are validated against their vault's CUE config with `cuengine`,
//! as in the CLI. On Android its Go bridge is a shared library of its own,
//! `libcue_bridge_android.so`, because Go cannot build a static archive for
//! Android; `build.rs` links it and `scripts/android.sh` builds it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use dern_atproto::oauth::{self, GrantSink, Loopback, OAuthGrant};
use dern_atproto::{AtprotoNetwork, PlcResolver, Session, Xrpc, resolve_identity};
use dern_core::crypto::VerifyingKey;
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::engine::Engine;
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::pairing::{Joiner, JoinerContext, PairingRole};
use dern_core::ports::{Publisher as _, SystemClock, TrustStore as _};
use dern_core::records::RootRecord;
use dern_core::recovery::RecoveryKit;
use dern_core::vault::VaultRef;
use dern_core::view::VaultView;
use dern_cue::CueEvaluator;
use dern_pairing::{JoinerHooks, MailboxChannel, PairingTicket, drive_joiner};
use dern_store::{
    AnyProtector, DeviceKeyProtector, Keyring, KeyringContents, OAuthSession, PassphraseProtector,
    SessionConfig, TursoTrustStore, sealed_scheme,
};
use futures_util::future::join_all;
use tokio::sync::Mutex;

mod autofill;
mod items;
mod sponsor;
mod totp;
mod vaults;

pub use autofill::{LoginEntry, SaveTarget, autofill_matches, autofill_save_target};
pub use items::{FieldSpec, ItemInput, ItemTypeInfo};
pub use sponsor::SponsorListener;
pub use totp::{TotpCode, totp_now};
pub use vaults::{AccountCheck, MemberInfo, ShareInvite};

uniffi::setup_scaffolding!();

/// The engine the app runs, with the CUE evaluator.
type MobileEngine = Engine<AtprotoNetwork, TursoTrustStore, SystemClock>;

/// How long the app waits for the user to approve the sign-in.
const SIGN_IN_TIMEOUT: Duration = Duration::from_mins(10);

/// The public PLC directory.
const PLC: &str = "https://plc.directory";

/// Anything that went wrong, as a message for the user.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum DernError {
    /// The operation failed.
    #[error("{reason}")]
    Failed {
        /// What went wrong. Not `message`, which clashes with Kotlin's
        /// `Throwable.message`.
        reason: String,
    },
}

impl DernError {
    fn new(reason: impl Into<String>) -> Self {
        Self::Failed {
            reason: reason.into(),
        }
    }
}

impl From<dern_core::Error> for DernError {
    fn from(e: dern_core::Error) -> Self {
        Self::new(e.to_string())
    }
}

type Result<T> = std::result::Result<T, DernError>;

/// Where this device is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DeviceStatus {
    /// Nothing is stored: pair or recover to set the device up.
    NotSetUp,
    /// A keyring is stored: unlock it (see [`DernClient::unlock_method`]).
    Locked,
    /// Unlocked and ready.
    Unlocked,
}

/// What seals this phone's keyring.
#[derive(Clone, uniffi::Enum)]
pub enum Protection {
    /// A passphrase the user types, stretched with Argon2id.
    Passphrase {
        /// The passphrase.
        passphrase: String,
    },
    /// A random 32-byte key the app keeps wrapped by the Android Keystore,
    /// released only after a biometric or screen-lock check.
    DeviceKey {
        /// The key.
        key: Vec<u8>,
    },
}

impl Protection {
    fn protector(&self) -> Result<AnyProtector> {
        match self {
            Self::Passphrase { passphrase } if passphrase.is_empty() => {
                Err(DernError::new("an empty passphrase is not allowed"))
            }
            Self::Passphrase { passphrase } => Ok(AnyProtector::Passphrase(
                PassphraseProtector::new(passphrase.clone()),
            )),
            Self::DeviceKey { key } => {
                let key: [u8; 32] = key
                    .as_slice()
                    .try_into()
                    .map_err(|_| DernError::new("the device key must be 32 bytes"))?;
                Ok(AnyProtector::DeviceKey(DeviceKeyProtector::new(key)))
            }
        }
    }
}

/// How the stored keyring is sealed, so the app asks for the right thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UnlockMethod {
    /// Type the passphrase.
    Passphrase,
    /// Unwrap the device key from the Keystore.
    DeviceKey,
}

/// The account and device the app is unlocked as.
#[derive(Debug, Clone, uniffi::Record)]
pub struct AccountInfo {
    /// Account DID.
    pub did: String,
    /// This device's id.
    pub device_id: String,
    /// This device's name.
    pub device_name: String,
}

/// A vault this device can open.
#[derive(Debug, Clone, uniffi::Record)]
pub struct VaultSummary {
    /// Full `at:space/...` reference.
    pub reference: String,
    /// Display name.
    pub name: String,
    /// The account that owns it.
    pub owner: String,
    /// Live items in it.
    pub item_count: u32,
    /// Warnings from verifying it, such as records that were dropped.
    pub warnings: Vec<String>,
    /// This account's role in it: `owner`, `writer` or `reader`.
    pub role: String,
}

/// An item in a vault listing.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemSummary {
    /// Name, unique within the vault.
    pub name: String,
    /// Type, such as `#Login`.
    pub kind: String,
    /// Someone who could read it lost access: rotate it at its source.
    pub needs_rotation: bool,
}

/// One named field of an item.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemField {
    /// Field name, such as `username`.
    pub key: String,
    /// Its value.
    pub value: String,
    /// Derived by the item's type rather than stored, such as
    /// `#Database.url`: it cannot be edited.
    pub derived: bool,
}

/// An item, decrypted.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemDetail {
    /// Name.
    pub name: String,
    /// Type, such as `#Login`.
    pub kind: String,
    /// The vault it lives in: differs from the one asked about when the
    /// item is shared through a link.
    pub vault: String,
    /// Version number.
    pub version: u64,
    /// Fields, by name.
    pub fields: Vec<ItemField>,
    /// Notes.
    pub notes: Option<String>,
    /// Someone who could read it lost access: rotate it at its source.
    pub needs_rotation: bool,
}

/// A device of this account.
#[derive(Debug, Clone, uniffi::Record)]
pub struct DeviceSummary {
    /// Device id.
    pub id: String,
    /// Name from its certificate.
    pub name: String,
    /// `full` or `machine`.
    pub kind: String,
    /// Whether it is the device the app runs on.
    pub this_device: bool,
}

/// What the app shows while it sets the device up. Called from Rust's
/// threads: hand the values to the UI thread.
#[uniffi::export(with_foreign)]
pub trait SetupListener: Send + Sync {
    /// Open this link in a browser so the user can approve the sign-in.
    fn open_sign_in(&self, url: String);
    /// Show this pairing ticket as a QR code (and as text to copy). An
    /// enrolled device scans it, or its user runs `dern device add -` and
    /// pastes it.
    fn show_ticket(&self, ticket: String);
    /// Show the pairing code to compare with the other device.
    fn show_pairing_code(&self, code: String);
}

struct Unlocked {
    engine: Arc<MobileEngine>,
    contents: KeyringContents,
}

/// The Dern client for one app install.
#[derive(uniffi::Object)]
pub struct DernClient {
    home: PathBuf,
    unlocked: Mutex<Option<Unlocked>>,
    /// How the keyring is sealed while unlocked, read by the OAuth grant
    /// sink each time a refresh token rotates.
    protection: Arc<std::sync::Mutex<Option<Protection>>>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// A client keeping its keyring and database in `home`, a directory
    /// private to the app.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(home: String) -> Arc<Self> {
        Arc::new(Self {
            home: PathBuf::from(home),
            unlocked: Mutex::new(None),
            protection: Arc::new(std::sync::Mutex::new(None)),
        })
    }

    /// Whether the device is set up, and if so whether it is unlocked.
    pub async fn status(&self) -> DeviceStatus {
        if self.unlocked.lock().await.is_some() {
            DeviceStatus::Unlocked
        } else if self.keyring_path().exists() {
            DeviceStatus::Locked
        } else {
            DeviceStatus::NotSetUp
        }
    }

    /// How the stored keyring is sealed, or `None` before setup.
    pub fn unlock_method(&self) -> Result<Option<UnlockMethod>> {
        Ok(match sealed_scheme(&self.keyring_path())?.as_deref() {
            None => None,
            Some(s) if s.starts_with("device-key") => Some(UnlockMethod::DeviceKey),
            Some(_) => Some(UnlockMethod::Passphrase),
        })
    }

    /// Opens the keyring with `protection` and resumes the PDS session.
    pub async fn unlock(&self, protection: Protection) -> Result<AccountInfo> {
        let ring = self.keyring(&protection)?;
        let contents = ring.load()?;
        if contents.identity.is_none() {
            return Err(DernError::new(
                "this device is not set up yet; pair it or recover it first",
            ));
        }
        self.activate(contents, protection).await
    }

    /// Seals the keyring with `protection` from now on, for example to move
    /// from a passphrase to a Keystore-held key. Needs the app unlocked.
    pub async fn change_protection(&self, protection: Protection) -> Result<()> {
        let guard = self.unlocked.lock().await;
        guard.as_ref().ok_or_else(locked)?;
        let current = self
            .protection
            .lock()
            .expect("lock")
            .clone()
            .ok_or_else(locked)?;
        let contents = self.keyring(&current)?.load()?;
        self.keyring(&protection)?.save(&contents)?;
        *self.protection.lock().expect("lock") = Some(protection);
        Ok(())
    }

    /// Forgets the unlocked keys. The keyring stays on disk.
    pub async fn lock(&self) {
        *self.unlocked.lock().await = None;
        *self.protection.lock().expect("lock") = None;
    }

    /// Sets this device up by pairing: signs in to `handle`'s PDS with
    /// OAuth, then uses `ticket` if the user scanned one from an enrolled
    /// device (`dern device add` shows one), or else shows a ticket for an
    /// enrolled device to scan, and waits to be enrolled. The two devices
    /// meet through the PDS. The keyring is sealed with `protection`.
    pub async fn pair(
        &self,
        handle: String,
        device_name: String,
        protection: Protection,
        ticket: Option<String>,
        listener: Arc<dyn SetupListener>,
    ) -> Result<AccountInfo> {
        let ticket = ticket.as_deref().map(PairingTicket::decode).transpose()?;
        let (ring, mut contents) = self.fresh_keyring(&protection)?;
        let net = sign_in(&handle, listener.as_ref()).await?;
        let did = net.did().to_owned();
        let store = self.store(&contents).await?;

        contents.state = contents.state.handle(DeviceEvent::BeginPairing)?.0;
        ring.save(&contents)?;

        let outcome = async {
            let ticket = ticket.unwrap_or_else(|| {
                let t = PairingTicket::generate();
                listener.show_ticket(t.encode());
                t
            });
            let machine = Joiner::new(JoinerContext {
                secret: ticket.secret.clone(),
                keys: DeviceKeys::generate(),
                name: device_name,
                kind: DeviceKind::Full,
            });
            let hooks = JoinerUi {
                store: &store,
                expected_did: &did,
                listener: listener.as_ref(),
            };
            let mut channel =
                MailboxChannel::open(&net, &ticket.secret, PairingRole::Joiner).await?;
            let result = drive_joiner(machine, &mut channel, &hooks).await;
            if result.is_err() {
                let _ = channel.close().await;
            }
            result
        }
        .await;

        match outcome {
            Ok(identity) => {
                contents.state = contents
                    .state
                    .handle(DeviceEvent::Paired {
                        did: identity.did.clone(),
                        device: identity.device.id(),
                    })?
                    .0;
                contents.identity = Some(identity);
                contents.session = Some(session_config(&net, &handle).await);
                ring.save(&contents)?;
                drop(store);
                self.activate(contents, protection).await
            }
            Err(e) => {
                contents.state = contents.state.handle(DeviceEvent::PairingFailed)?.0;
                ring.save(&contents)?;
                Err(e.into())
            }
        }
    }

    /// Sets this device up from the recovery kit: signs in to `handle`'s
    /// PDS with OAuth and certifies a new device with the kit. The keyring
    /// is sealed with `protection`.
    pub async fn recover(
        &self,
        handle: String,
        recovery_kit: String,
        device_name: String,
        protection: Protection,
        listener: Arc<dyn SetupListener>,
    ) -> Result<AccountInfo> {
        let kit = RecoveryKit::parse(&recovery_kit)?;
        drop(recovery_kit);
        let (ring, mut contents) = self.fresh_keyring(&protection)?;
        let net = sign_in(&handle, listener.as_ref()).await?;
        let session = session_config(&net, &handle).await;
        let store = self.store(&contents).await?;
        let (engine, _failed) =
            Engine::recover(net, store, SystemClock, &kit, &device_name).await?;
        drop(kit);
        let me = engine.identity().clone();
        contents.state = contents
            .state
            .handle(DeviceEvent::InitAccount {
                did: me.did.clone(),
                device: me.device.id(),
            })?
            .0;
        contents.identity = Some(me);
        contents.session = Some(session);
        ring.save(&contents)?;
        drop(engine);
        self.activate(contents, protection).await
    }

    /// The account and device the app is unlocked as.
    pub async fn account(&self) -> Result<AccountInfo> {
        let guard = self.unlocked.lock().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(account_info(unlocked.engine.identity()))
    }

    /// This account's trust anchor, for others to check before sharing.
    pub async fn trust_anchor(&self) -> Result<String> {
        let engine = self.engine().await?;
        Ok(engine.trust_anchor().await?.to_string())
    }

    /// This account's devices.
    pub async fn devices(&self) -> Result<Vec<DeviceSummary>> {
        let engine = self.engine().await?;
        let me = engine.identity().device.id();
        let account = engine.devices().await?;
        Ok(account
            .devices
            .iter()
            .map(|(id, d)| DeviceSummary {
                id: id.to_string(),
                name: d.name.clone(),
                kind: d.kind.as_str().to_owned(),
                this_device: *id == me,
            })
            .collect())
    }

    /// The vaults this device can open, synced with the network, all at
    /// once. Vaults that fail to verify are left out.
    pub async fn vaults(&self) -> Result<Vec<VaultSummary>> {
        let engine = self.engine().await?;
        let vaults = engine.list_vaults().await?;
        let views = join_all(vaults.iter().map(|v| engine.open_vault(v))).await;
        Ok(summaries(&engine, vaults.iter().zip(views)))
    }

    /// The vaults this device holds, as it last saw them, without the
    /// network: kept in memory since the last sync, or read from the
    /// encrypted cache and verified again. Empty if nothing is cached. Show
    /// these at once, then call [`DernClient::vaults`] to sync.
    pub async fn cached_vaults(&self) -> Result<Vec<VaultSummary>> {
        let engine = self.engine().await?;
        let vaults = engine.trust().known_vaults().await?;
        let views = join_all(vaults.iter().map(|v| engine.open_cached(v))).await;
        Ok(summaries(
            &engine,
            vaults
                .iter()
                .zip(views)
                .filter_map(|(v, view)| view.transpose().map(|view| (v, view))),
        ))
    }

    /// Syncs one vault with the network.
    pub async fn sync_vault(&self, vault: String) -> Result<VaultSummary> {
        let engine = self.engine().await?;
        let vault = VaultRef::parse(&vault)?;
        let view = engine.open_vault(&vault).await?;
        Ok(vault_summary(&engine, &vault, &view))
    }

    /// The live items in a vault, as this device last saw it: see
    /// [`DernClient::sync_vault`].
    pub async fn items(&self, vault: String) -> Result<Vec<ItemSummary>> {
        let engine = self.engine().await?;
        let view = engine.read_vault(&VaultRef::parse(&vault)?).await?;
        Ok(view
            .items()
            .values()
            .map(|i| ItemSummary {
                name: i.plaintext.name.clone(),
                kind: i.plaintext.kind.as_str().to_owned(),
                needs_rotation: i.plaintext.needs_rotation,
            })
            .collect())
    }

    /// One item, decrypted. A shared item's link is followed.
    pub async fn item(&self, vault: String, name: String) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let item = engine.read_item(&VaultRef::parse(&vault)?, &name).await?;
        Ok(ItemDetail {
            name: item.plaintext.name.clone(),
            kind: item.plaintext.kind.as_str().to_owned(),
            vault: item.vault.to_string(),
            version: item.version,
            fields: fields_of(&item.plaintext.fields, &item.value),
            notes: item.plaintext.notes.clone(),
            needs_rotation: item.plaintext.needs_rotation,
        })
    }
}

impl DernClient {
    fn keyring_path(&self) -> PathBuf {
        self.home.join("keyring.json")
    }

    fn keyring(&self, protection: &Protection) -> Result<Keyring<AnyProtector>> {
        Ok(Keyring::new(self.keyring_path(), protection.protector()?))
    }

    /// The keyring for a device being set up. A keyring left in `Pairing`
    /// by an abandoned attempt is reset to `Fresh`; one with an identity is
    /// refused.
    fn fresh_keyring(
        &self,
        protection: &Protection,
    ) -> Result<(Keyring<AnyProtector>, KeyringContents)> {
        let ring = self.keyring(protection)?;
        let mut contents = ring.load()?;
        if contents.identity.is_some() {
            return Err(DernError::new("this device is already set up"));
        }
        if contents.state == DeviceState::Pairing {
            contents.state = contents.state.handle(DeviceEvent::PairingFailed)?.0;
        }
        // A trust store from an abandoned attempt may be sealed under a key
        // that was never saved: start this one with an empty store.
        TursoTrustStore::discard(&self.home.join("dern.db"))?;
        Ok((ring, contents))
    }

    async fn store(&self, contents: &KeyringContents) -> Result<TursoTrustStore> {
        std::fs::create_dir_all(&self.home).map_err(|e| DernError::new(e.to_string()))?;
        Ok(TursoTrustStore::open(&self.home.join("dern.db"), &contents.db_key).await?)
    }

    /// Builds the engine for an enrolled keyring and keeps it.
    async fn activate(
        &self,
        contents: KeyringContents,
        protection: Protection,
    ) -> Result<AccountInfo> {
        contents.state.require_active()?;
        let identity = contents
            .identity
            .clone()
            .ok_or_else(|| DernError::new("keyring has no identity"))?;
        let session = contents
            .session
            .clone()
            .ok_or_else(|| DernError::new("keyring has no PDS session"))?;
        *self.protection.lock().expect("lock") = Some(protection);
        let net = self.network(&session).await?;
        if net.did() != identity.did {
            return Err(DernError::new(
                "the PDS session is for a different account than this device",
            ));
        }
        let store = self.store(&contents).await?;
        let info = account_info(&identity);
        let engine = Arc::new(
            Engine::new(net, store, SystemClock, identity).with_evaluator(Arc::new(CueEvaluator)),
        );
        *self.unlocked.lock().await = Some(Unlocked { engine, contents });
        Ok(info)
    }

    async fn engine(&self) -> Result<Arc<MobileEngine>> {
        let guard = self.unlocked.lock().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        debug_assert!(unlocked.contents.identity.is_some());
        Ok(Arc::clone(&unlocked.engine))
    }

    /// Resumes the stored session. Rotated OAuth refresh tokens are written
    /// back to the keyring at once, as the CLI does.
    async fn network(&self, session: &SessionConfig) -> Result<AtprotoNetwork> {
        let o = session.oauth.as_ref().ok_or_else(|| {
            DernError::new("the app signs in with OAuth only; set the device up again")
        })?;
        let s = Session::oauth(Xrpc::new(), to_grant(o), None, Some(self.grant_sink()))
            .await
            .map_err(|e| DernError::new(format!("resuming the OAuth session: {e}")))?;
        Ok(AtprotoNetwork::new(
            s,
            Arc::new(PlcResolver::new(&session.plc)),
        ))
    }

    /// Saves rotated grants under whatever protects the keyring now, so a
    /// change of protection never strands a single-use refresh token.
    fn grant_sink(&self) -> GrantSink {
        let path = self.keyring_path();
        let protection = Arc::clone(&self.protection);
        Arc::new(move |grant: &OAuthGrant| {
            let Some(current) = protection.lock().expect("lock").clone() else {
                return;
            };
            let Ok(protector) = current.protector() else {
                return;
            };
            let ring = Keyring::new(&path, protector);
            let Ok(mut contents) = ring.load() else {
                return;
            };
            let Some(stored) = contents.session.as_mut().and_then(|s| s.oauth.as_mut()) else {
                return;
            };
            if stored.did == grant.did {
                *stored = from_grant(grant);
                let _ = ring.save(&contents);
            }
        })
    }
}

/// The stored fields, then the fields the item's type derived, as
/// evaluated.
fn fields_of(
    stored: &std::collections::BTreeMap<String, String>,
    value: &serde_json::Value,
) -> Vec<ItemField> {
    let mut out: Vec<ItemField> = stored
        .iter()
        .map(|(key, value)| ItemField {
            key: key.clone(),
            value: value.clone(),
            derived: false,
        })
        .collect();
    if let serde_json::Value::Object(evaluated) = value {
        for (key, v) in evaluated {
            if stored.contains_key(key) {
                continue;
            }
            let value = match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            out.push(ItemField {
                key: key.clone(),
                value,
                derived: true,
            });
        }
    }
    out
}

/// Summaries of the vaults that opened, sorted by name.
fn summaries<'a>(
    engine: &MobileEngine,
    opened: impl Iterator<Item = (&'a VaultRef, dern_core::Result<VaultView>)>,
) -> Vec<VaultSummary> {
    let mut out: Vec<_> = opened
        .filter_map(|(vault, view)| Some(vault_summary(engine, vault, &view.ok()?)))
        .collect();
    out.sort_by_key(|v| v.name.to_lowercase());
    out
}

fn vault_summary(engine: &MobileEngine, vault: &VaultRef, view: &VaultView) -> VaultSummary {
    VaultSummary {
        reference: vault.to_string(),
        name: view.name.clone(),
        owner: vault.authority().to_owned(),
        item_count: u32::try_from(view.items().len()).unwrap_or(u32::MAX),
        warnings: view.warnings.clone(),
        role: vaults::my_role(engine, view),
    }
}

fn locked() -> DernError {
    DernError::new("Dern is locked")
}

fn account_info(identity: &LocalIdentity) -> AccountInfo {
    AccountInfo {
        did: identity.did.clone(),
        device_id: identity.device.id().to_string(),
        device_name: identity.name.clone(),
    }
}

/// Signs in to `handle`'s PDS with OAuth, through a loopback redirect that
/// the phone's browser reaches on `127.0.0.1`.
async fn sign_in(handle: &str, listener: &dyn SetupListener) -> Result<AtprotoNetwork> {
    let handle = handle.trim().trim_start_matches('@');
    let xrpc = Xrpc::new();
    let resolver = Arc::new(PlcResolver::new(PLC));
    let did = resolve_identity(&xrpc, None, handle)
        .await
        .map_err(|e| DernError::new(format!("resolving {handle}: {e}")))?;
    let loopback = Loopback::bind()?;
    let hint = (!handle.starts_with("did:")).then_some(handle);
    let auth = oauth::authorize(
        &xrpc,
        resolver.as_ref(),
        &did,
        hint,
        loopback.redirect_uri(),
    )
    .await
    .map_err(|e| DernError::new(format!("starting OAuth sign-in: {e}")))?;
    listener.open_sign_in(auth.url().to_owned());
    let query = loopback.wait(SIGN_IN_TIMEOUT).await?;
    let (grant, access) = auth.complete(&xrpc, &query).await?;
    let session = Session::oauth(xrpc, grant, Some(access), None).await?;
    if session.did() != did {
        return Err(DernError::new(format!(
            "signed in as {}, not {did}",
            session.did()
        )));
    }
    Ok(AtprotoNetwork::new(session, resolver))
}

async fn session_config(net: &AtprotoNetwork, handle: &str) -> SessionConfig {
    let s = net.session();
    SessionConfig {
        pds: s.pds().to_owned(),
        identifier: handle.to_owned(),
        password: String::new(),
        plc: PLC.to_owned(),
        oauth: s.oauth_grant().await.as_ref().map(from_grant),
    }
}

struct JoinerUi<'a> {
    store: &'a TursoTrustStore,
    expected_did: &'a str,
    listener: &'a dyn SetupListener,
}

#[async_trait]
impl JoinerHooks for JoinerUi<'_> {
    fn show_sas(&self, sas: &str) {
        self.listener.show_pairing_code(sas.to_owned());
    }

    async fn store_identity(
        &self,
        identity: &LocalIdentity,
        root: &RootRecord,
    ) -> dern_core::Result<()> {
        if identity.did != self.expected_did {
            return Err(dern_core::Error::Protocol(format!(
                "sponsor is {} but this device signed in as {}",
                identity.did, self.expected_did
            )));
        }
        self.store
            .pin_root(&identity.did, &VerifyingKey::from_bytes(&root.root_key)?)
            .await
    }
}

fn to_grant(o: &OAuthSession) -> OAuthGrant {
    OAuthGrant {
        did: o.did.clone(),
        pds: o.pds.clone(),
        issuer: o.issuer.clone(),
        token_endpoint: o.token_endpoint.clone(),
        client_id: o.client_id.clone(),
        dpop_key: o.dpop_key.clone(),
        refresh_token: o.refresh_token.clone(),
    }
}

fn from_grant(g: &OAuthGrant) -> OAuthSession {
    OAuthSession {
        did: g.did.clone(),
        pds: g.pds.clone(),
        issuer: g.issuer.clone(),
        token_endpoint: g.token_endpoint.clone(),
        client_id: g.client_id.clone(),
        dpop_key: g.dpop_key.clone(),
        refresh_token: g.refresh_token.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::crypto::SymmetricKey;

    #[tokio::test]
    async fn a_new_install_is_not_set_up() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        assert_eq!(client.status().await, DeviceStatus::NotSetUp);
        assert!(client.vaults().await.is_err());
        assert!(client.unlock(pass("pass")).await.is_err());
        assert_eq!(client.unlock_method().unwrap(), None);
    }

    #[tokio::test]
    async fn empty_passphrases_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        assert!(client.unlock(pass("")).await.is_err());
        assert!(
            client
                .unlock(Protection::DeviceKey { key: vec![1; 31] })
                .await
                .is_err(),
            "device keys are 32 bytes"
        );
    }

    #[tokio::test]
    async fn an_abandoned_pairing_is_reset() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let ring = client.keyring(&pass("pass")).unwrap();
        let mut contents = ring.load().unwrap();
        contents.state = contents.state.handle(DeviceEvent::BeginPairing).unwrap().0;
        ring.save(&contents).unwrap();
        assert_eq!(client.status().await, DeviceStatus::Locked);
        assert_eq!(
            client.unlock_method().unwrap(),
            Some(UnlockMethod::Passphrase)
        );
        let (_, contents) = client.fresh_keyring(&pass("pass")).unwrap();
        assert_eq!(contents.state, DeviceState::Fresh);
        assert!(client.fresh_keyring(&pass("wrong")).is_err());
    }

    #[tokio::test]
    async fn a_store_from_an_abandoned_set_up_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        // An earlier attempt made the store, then failed before saving its key.
        drop(
            TursoTrustStore::open(&dir.path().join("dern.db"), &SymmetricKey::generate())
                .await
                .unwrap(),
        );
        let (_, contents) = client.fresh_keyring(&pass("pass")).unwrap();
        assert!(client.store(&contents).await.is_ok());
    }

    #[tokio::test]
    async fn a_keystore_key_seals_the_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let key = Protection::DeviceKey { key: vec![9; 32] };
        let ring = client.keyring(&key).unwrap();
        ring.save(&ring.load().unwrap()).unwrap();
        assert_eq!(
            client.unlock_method().unwrap(),
            Some(UnlockMethod::DeviceKey)
        );
        assert!(client.fresh_keyring(&key).is_ok());
        assert!(
            client
                .fresh_keyring(&Protection::DeviceKey { key: vec![8; 32] })
                .is_err()
        );
        assert!(client.fresh_keyring(&pass("pass")).is_err());
    }

    fn pass(p: &str) -> Protection {
        Protection::Passphrase {
            passphrase: p.into(),
        }
    }
}
