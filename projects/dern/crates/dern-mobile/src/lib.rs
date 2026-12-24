//! Dern for mobile apps.
//!
//! [`DernClient`] is what the Android and iOS apps call, through bindings that
//! `UniFFI` generates. It does what the CLI does for a device that joins an existing
//! account: sign in with OAuth, enrol by pairing with an enrolled device or
//! by verifying a recovery credential, then read vaults and items. It can also add
//! other devices, vouching for them itself.
//!
//! Items are validated against their vault's CUE config with `dern-cue`,
//! as in the CLI. Its evaluator, rscue, is pure Rust, so it is compiled into
//! this library like any other dependency on every platform.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use dern_atproto::oauth::{
    self, GrantSink, Loopback, ManualCallback, OAuthGrant, validate_manual_callback_url,
};
use dern_atproto::{
    AtprotoNetwork, DidResolver, PdsPurgePlan, PdsPurgeReport, PlcResolver, Session, Xrpc,
    resolve_identity,
};
use dern_core::cert::VerifiedAccount;
use dern_core::crypto::SymmetricKey;
use dern_core::crypto::VerifyingKey;
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::engine::{Engine, PERSONAL_SKEY};
use dern_core::export_auth::{ExportAuthorization, ExportFormat};
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{DeviceId, DeviceKeys, DeviceKind, LocalIdentity};
use dern_core::nsid;
use dern_core::pairing::{Joiner, JoinerContext, PairingRole};
use dern_core::ports::{Clock as _, Publisher as _, SystemClock};
use dern_core::records::RootRecord;

use dern_core::vault::VaultRef;
use dern_core::view::{VaultView, ViewItem};
use dern_cue::CueEvaluator;
use dern_pairing::{JoinerHooks, MailboxChannel, PairingTicket, drive_joiner};
use dern_session::Generation;
use dern_store::{
    AccountProfile, AnyProtector, DeviceKeyProtector, Keyring, KeyringContents, OAuthSession,
    PassphraseProtector, SessionConfig, TursoTrustStore, sealed_scheme,
};
use futures_util::future::join_all;
use tokio::sync::Mutex;
use zeroize::{Zeroize, Zeroizing};

mod account_passkeys;
pub use account_passkeys::{
    PasskeySetup, PasskeySetupResult, RecoveryAction, RecoveryAssertion, RecoveryPasskeys,
    RecoveryProvider, RecoverySettings,
};
mod autofill;
mod clipboard;
mod fill;
mod icons;
mod import_export;
mod introduce;
mod items;
mod outbox;
mod passkey_transfer;
mod passkeys;
mod qr;
mod reauth;
mod session;
mod shamir;
mod sponsor;
#[cfg(feature = "test-support")]
pub mod test_support;
mod totp;
mod trusted_apps;
mod unlock_attempts;
mod vaults;
mod watchtower;

pub use passkey_transfer::{
    PasskeyChoice, PasskeyChoiceOutcome, PasskeyChoiceResult, ReceivedPasskey,
    ReceivedPasskeyStatus,
};
pub use passkeys::{
    AssetLinksResult, CallerInfo, PasskeyAssertionParams, PasskeyAssertionResult,
    PasskeyClientData, PasskeyCreateParams, PasskeyCreatedResult, PasskeySummary,
    android_apk_key_hash_origin, passkey_assertion_client_data, privileged_browser_allowlist_json,
    trusted_browsers_version, verify_android_asset_links,
};

pub use autofill::{
    CardEntry, IdentityEntry, LoginEntry, SaveTarget, TotpEntry, autofill_matches,
    autofill_save_target, autofill_unpinned_app_matches,
};
pub use clipboard::{
    ClipboardOwnership, ClipboardSink, ClipboardSinkError, ClipboardSinkRecord, ClipboardStatus,
    SecretCopyKind, sensitive_clipboard_ttl_secs,
};
pub use fill::{
    AutofillOverride, AutofillTarget, CardFill, FillCredential, FillFieldChoice, IdentityFill,
    OverrideConfirmation, ServiceIdentifier, ServiceIdentifierKind,
};
pub use icons::{IconHttpResponse, IconTransport};
pub use import_export::{
    DernBackupHeaderInfo, ImportApplyResult, ImportConflictInfo, ImportDuplicatePolicy,
    ImportPreviewInfo, ImportSourceFormat, ImportTypeCount, ImportWarningInfo,
    PlaintextExportResult, PlannedImportVaultInfo, inspect_dern_backup,
};
pub use introduce::IntroductionListener;
pub use items::{
    AttachmentSummary, CustomFieldEntry, CustomSectionEntry, FieldSpec, FieldTier,
    ItemHistoryVersion, ItemInput, ItemTypeInfo, ItemVersionDiffEntry, RichItemInput,
    UrlBindingEntry, VaultItemSummary, is_secret_field,
};
pub use outbox::{
    ConflictBranch, OutboxConflictEntry, OutboxFlushSummary, PendingWriteSummary,
    VaultConflictEntry,
};
pub use qr::{QrMatrix, qr_matrix};
pub use reauth::{
    ReauthChallenge, ReauthProof, ReauthScope, ReauthTicket,
    passkey_registration_verification_message, passkey_user_verification_message,
};
pub use session::{
    LockListener, LockReason, SessionConfiguration, SessionPolicy, SessionPolicyLimits,
    SessionProcess, SessionState, UnlockOrigin, session_policy_limits,
};
pub use shamir::{ShamirSecretInfo, ShamirShareInfo, ShamirSplitInfo};
pub use sponsor::SponsorListener;
pub use totp::{TotpCode, totp_now, validate_totp_secret};
pub use trusted_apps::TrustedApp;
pub use vaults::{AccountCheck, MemberInfo, ShareInvite};
pub use watchtower::{
    GeneratedSecretInfo, GeneratorHistoryInfo, GeneratorParams, GeneratorStrengthInfo,
    SshKeyAlgorithm, SshKeyCheck, WatchtowerFindingInfo, WatchtowerRelatedItem,
    WatchtowerReportInfo, WatchtowerSummaryInfo,
};

uniffi::setup_scaffolding!();

/// The engine the app runs, with the CUE evaluator.
type MobileEngine = Engine<AtprotoNetwork, TursoTrustStore, SystemClock>;

/// How long the app waits for the user to approve the sign-in.
const SIGN_IN_TIMEOUT: Duration = Duration::from_mins(10);

/// How long a previewed PDS purge OAuth session remains valid for confirmation reuse.
const PENDING_PURGE_TTL: Duration = Duration::from_mins(10);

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
    /// The stored OAuth session expired or was revoked: re-authenticate
    /// with [`DernClient::reauthorize`].
    #[error("{reason}")]
    SessionExpired {
        /// What went wrong.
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
        match &e {
            dern_core::Error::Port {
                port: "session-expired",
                ..
            } => Self::SessionExpired {
                reason: "Your sign-in session expired. Sign in again to sync.".into(),
            },
            dern_core::Error::NotAuthorized(detail)
                if detail.contains("OAuth session has ended") =>
            {
                Self::SessionExpired {
                    reason: "Your sign-in session expired. Sign in again to sync.".into(),
                }
            }
            _ => Self::new(e.to_string()),
        }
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
#[derive(Clone, Zeroize, uniffi::Enum)]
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
                PassphraseProtector::new(passphrase.clone())?,
            )),
            Self::DeviceKey { key } => {
                let key: Zeroizing<[u8; 32]> = Zeroizing::new(
                    key.as_slice()
                        .try_into()
                        .map_err(|_| DernError::new("the device key must be 32 bytes"))?,
                );
                Ok(AnyProtector::DeviceKey(DeviceKeyProtector::new(*key)))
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

/// One account profile enrolled in this device's keyring.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountProfileSummary {
    /// Human-readable label (such as `"Personal"` or `"Work"`).
    pub label: String,
    /// Account DID (`did:plc:...` or `did:web:...`).
    pub did: String,
    /// Handle or login identifier from the stored PDS session, if known.
    pub handle: Option<String>,
    /// Enrolled device identifier on this account, if set up.
    pub device_id: Option<String>,
    /// Enrolled device name on this account, if set up.
    pub device_name: Option<String>,
    /// Whether this profile is currently active.
    pub active: bool,
}

/// Search hit from the encrypted local item index.
#[allow(clippy::struct_excessive_bools)] // flat UniFFI record matching IndexedItemMeta booleans
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SearchItemSummary {
    /// Vault `at:space/...` reference holding this item.
    pub vault: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Item display name.
    pub name: String,
    /// Item type, such as `#Login` or `#Passkey`.
    pub kind: String,
    /// User-defined tags.
    pub tags: Vec<String>,
    /// Associated URLs / `androidapp://` identifiers.
    pub urls: Vec<String>,
    /// Whether the item is pinned as a favourite.
    pub favorite: bool,
    /// Whether the item is archived.
    pub archived: bool,
    /// Whether the item is in Trash.
    pub trashed: bool,
    /// Whether the item holds a TOTP secret.
    pub has_totp: bool,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: u64,
    /// The name the item signs in with, when its type has one that is not
    /// secret.
    #[uniffi(default = None)]
    pub username: Option<String>,
    /// The last four digits of a payment card's number.
    #[uniffi(default = None)]
    pub card_ending: Option<String>,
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
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemSummary {
    /// Stable item identifier.
    pub item_id: String,
    /// Name, unique within the vault.
    pub name: String,
    /// Type, such as `#Login`.
    pub kind: String,
    /// Someone who could read it lost access: rotate it at its source.
    pub needs_rotation: bool,
    /// User-defined tags.
    pub tags: Vec<String>,
    /// Whether the item is pinned as a favourite.
    pub favorite: bool,
    /// Whether the item is archived.
    pub archived: bool,
    /// Whether the item is in Trash.
    pub trashed: bool,
    /// Whether the item carries a TOTP secret.
    pub has_totp: bool,
    /// Whether the item carries a passkey.
    pub has_passkey: bool,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: u64,
    /// Soft-delete timestamp in Unix seconds if in Trash.
    pub deleted_at: Option<u64>,
    /// The name the item signs in with, when its type has one that is not
    /// secret.
    #[uniffi(default = None)]
    pub username: Option<String>,
    /// The last four digits of a payment card's number.
    #[uniffi(default = None)]
    pub card_ending: Option<String>,
}

/// One named field of an item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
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
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemDetail {
    /// Stable item identifier.
    pub item_id: String,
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
    /// User-defined tags.
    pub tags: Vec<String>,
    /// Favourite flag.
    pub favorite: bool,
    /// Archived flag.
    pub archived: bool,
    /// Soft-deleted into Trash.
    pub trashed: bool,
    /// Multi-URL bindings.
    pub urls: Vec<UrlBindingEntry>,
    /// Custom sections.
    pub sections: Vec<CustomSectionEntry>,
    /// Encrypted file attachments.
    pub attachments: Vec<AttachmentSummary>,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
    /// Last modification timestamp in Unix seconds.
    pub updated_at: u64,
    /// Soft-delete timestamp in Unix seconds if in Trash.
    pub deleted_at: Option<u64>,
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
    /// Device id that vouched for this device, or `None` if root-certified.
    pub issuer_id: Option<String>,
    /// Name of the vouching device, if known.
    pub issuer_name: Option<String>,
    /// Whether this device has been revoked.
    pub revoked: bool,
}

/// Impact preview before revoking a device.
#[derive(Debug, Clone, uniffi::Record)]
pub struct RevokePreview {
    /// Target device id.
    pub target_id: String,
    /// Target device name.
    pub target_name: String,
    /// Other active devices that would also be revoked via vouch cascade.
    pub cascade_revoked: Vec<DeviceSummary>,
    /// `true` if revoking the target would also revoke this phone itself.
    pub would_revoke_this_device: bool,
}

/// Result of revoking a device and rotating owned vaults.
#[derive(Debug, Clone, uniffi::Record)]
pub struct RevokeDeviceResult {
    /// Owned vault references whose keys were rotated.
    pub rotated_vaults: Vec<String>,
    /// Vault references that could not be rotated (`vault: reason`).
    pub failed_vaults: Vec<String>,
    /// Other devices revoked by vouch cascade.
    pub cascade_revoked_ids: Vec<String>,
}

/// Summary of Dern public records and spaces discovered or deleted on a PDS.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PdsPurgeSummary {
    /// Account DID targeted by the preview or purge.
    pub did: String,
    /// Number of public Dern repo records (`root`, `rootRotation`, `device`, `revocation`).
    pub public_record_count: u32,
    /// Owned Dern vault space references (`at:space/...`).
    pub owned_vault_spaces: Vec<String>,
    /// Owned Dern pairing space references (`at:space/...`).
    pub pairing_spaces: Vec<String>,
    /// Shared Dern vault space references owned by other DIDs (kept intact on purge).
    pub shared_vault_spaces: Vec<String>,
    /// Number of own records across vault and pairing spaces.
    pub space_record_count: u32,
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
    /// Show the pairing code and block until the user confirms it matches
    /// the other device (`true`), or rejects it (`false`). Called on a
    /// thread that may block.
    fn approve_pairing_code(&self, code: String) -> bool;
}

/// What the app shows when re-authenticating an expired OAuth session.
#[uniffi::export(with_foreign)]
pub trait SignInListener: Send + Sync {
    /// Open this link in a browser so the user can approve the sign-in.
    fn open_sign_in(&self, url: String);
}

struct Unlocked {
    engine: Arc<MobileEngine>,
    contents: KeyringContents,
}

struct PendingOAuth {
    id: u64,
    expected_port: u16,
    expected_state: Zeroizing<String>,
    tx: tokio::sync::oneshot::Sender<ManualCallback>,
}

#[derive(Default)]
struct PendingOAuthSlot {
    seq: AtomicU64,
    entry: std::sync::Mutex<Option<PendingOAuth>>,
}

struct PendingOAuthGuard {
    id: u64,
    slot: Arc<PendingOAuthSlot>,
}

impl Drop for PendingOAuthGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.slot.entry.lock()
            && guard.as_ref().is_some_and(|e| e.id == self.id)
        {
            *guard = None;
        }
    }
}

impl PendingOAuthSlot {
    fn register(
        self: &Arc<Self>,
        loopback: &Loopback,
        state: &str,
    ) -> Result<(
        tokio::sync::oneshot::Receiver<ManualCallback>,
        PendingOAuthGuard,
    )> {
        let id = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let prev = {
            let mut guard = self
                .entry
                .lock()
                .map_err(|_| DernError::new("pending OAuth lock poisoned"))?;
            guard.replace(PendingOAuth {
                id,
                expected_port: loopback.port(),
                expected_state: Zeroizing::new(state.to_owned()),
                tx,
            })
        };
        if let Some(old) = prev {
            let _ = old.tx.send(ManualCallback::Cancelled);
        }
        Ok((
            rx,
            PendingOAuthGuard {
                id,
                slot: Arc::clone(self),
            },
        ))
    }
}

struct PendingPurgeSession {
    did: String,
    net: AtprotoNetwork,
    expires_at: std::time::Instant,
}

/// The Dern client for one app install.
#[derive(uniffi::Object)]
pub struct DernClient {
    home: PathBuf,
    unlocked: Mutex<Option<Unlocked>>,
    draft_saves: Mutex<()>,
    publishing: Mutex<()>,
    /// Prevent competing ceremonies in the same app, including replace-all.
    recovery_operation: Mutex<()>,
    /// How the keyring is sealed while unlocked, read by the OAuth grant
    /// sink each time a refresh token rotates.
    protection: Arc<std::sync::Mutex<Option<Zeroizing<Protection>>>>,
    pending_oauth: Arc<PendingOAuthSlot>,
    pending_purge: Mutex<Option<PendingPurgeSession>>,
    /// Bumped by every [`DernClient::lock`], under the `unlocked` mutex. A
    /// flow that unlocks reads it when it starts, and refuses to publish its
    /// unlocked state when a lock ran in between; a flow that returns a
    /// secret refuses to return it.
    lock_generation: Generation,
    /// Serialises every check of an unlock secret, so parallel guesses
    /// cannot slip past the persisted wrong-attempt count.
    unlock_attempts: Mutex<()>,
    /// The session a client made with [`DernClient::with_session`] runs;
    /// `None` for [`DernClient::new`], whose app decides when to lock.
    session: Option<Arc<session::Session>>,
    /// Told about every lock.
    lock_listener: std::sync::Mutex<Option<Arc<dyn LockListener>>>,
    /// Woken by every lock, so a blocked set-up or sponsor approval
    /// resolves as refused at once.
    lock_signal: tokio::sync::Notify,
    /// The platform clipboard the app registered.
    clipboard_sink: std::sync::Mutex<Option<Arc<dyn ClipboardSink>>>,
    /// The live secret clip and its wipe.
    clipboard: Mutex<clipboard::ClipboardState>,
    /// Outstanding re-authentication challenges and tickets, in memory
    /// only; every lock clears them.
    reauth_tickets: std::sync::Mutex<dern_session::reauth::Tickets>,
    /// Autofill releases that relied on the user's confirmation.
    autofill_overrides: std::sync::Mutex<fill::OverrideLog>,
    /// Website icons fetched while unlocked; emptied by every lock.
    icons: std::sync::Mutex<icons::IconCache>,
    /// Passkeys another password manager sent, until they are saved. They
    /// outlive a lock, for a bounded time.
    passkey_transfer: Arc<passkey_transfer::TransferSlot>,
    /// Runs just before a secret result is checked against the lock
    /// generation, so tests can lock while the call is in flight.
    #[cfg(feature = "test-support")]
    release_hook: std::sync::Mutex<Option<test_support::ReleaseHook>>,
}

impl Drop for DernClient {
    fn drop(&mut self) {
        self.close_session();
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// A client keeping its keyring and database in `home`, a directory
    /// private to the app.
    #[uniffi::constructor]
    #[must_use]
    pub fn new(home: String) -> Arc<Self> {
        Arc::new(Self::build(home, None))
    }

    /// Validates a manually pasted OAuth redirect URL and delivers it to the
    /// currently waiting loopback sign-in listener.
    ///
    /// Invalid URLs, mismatched ports, or mismatched CSRF `state` parameters
    /// return an error while leaving the live loopback listener active so the
    /// user can retry or let the browser finish.
    #[allow(clippy::needless_pass_by_value)] // UniFFI passes String arguments by value.
    pub fn submit_oauth_callback(&self, callback_url: String) -> Result<()> {
        let callback_url = Zeroizing::new(callback_url);
        let (tx, query) = {
            let mut guard = self
                .pending_oauth
                .entry
                .lock()
                .map_err(|_| DernError::new("pending OAuth lock poisoned"))?;
            let (port, state) = match guard.as_ref() {
                Some(pending) => (pending.expected_port, pending.expected_state.as_str()),
                None => {
                    return Err(DernError::new(
                        "no sign-in is currently waiting for a callback",
                    ));
                }
            };
            let query = validate_manual_callback_url(&callback_url, port, state)
                .map_err(|e| DernError::new(e.to_string()))?;
            let pending = guard
                .take()
                .ok_or_else(|| DernError::new("no sign-in is currently waiting for a callback"))?;
            (pending.tx, query)
        };
        tx.send(ManualCallback::CallbackQuery(query))
            .map_err(|_| DernError::new("sign-in already completed"))
    }

    /// Cancels any in-flight OAuth browser sign-in wait so the waiting setup,
    /// re-authorization, or PDS reset flow returns promptly.
    pub fn cancel_pending_oauth(&self) {
        let pending = self
            .pending_oauth
            .entry
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        if let Some(pending) = pending {
            let _ = pending.tx.send(ManualCallback::Cancelled);
        }
    }

    /// Whether the device is set up, and if so whether it is unlocked.
    pub async fn status(&self) -> DeviceStatus {
        if self.unlocked_guard().await.is_some() {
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

    /// Whether `protection` opens the stored keyring. An app that made a new
    /// device key asks this after a set-up or a change of protection failed:
    /// the keyring may already be sealed with that key, and then the app must
    /// keep it, or nothing opens the keyring again.
    pub async fn keyring_opens_with(&self, protection: Protection) -> bool {
        let protection = Zeroizing::new(protection);
        let path = self.keyring_path();
        let Ok(protector) = protection.protector() else {
            return false;
        };
        tokio::task::spawn_blocking(move || {
            path.exists() && Keyring::new(&path, protector).load().is_ok()
        })
        .await
        .unwrap_or(false)
    }

    /// Opens the keyring with `protection` and resumes the PDS session
    /// locally without requiring network access. On a client made with
    /// [`DernClient::with_session`] this is an unlock in the main app, or in
    /// the extension when the client runs in an extension process.
    pub async fn unlock(&self, protection: Protection) -> Result<AccountInfo> {
        self.unlock_with_origin(protection, UnlockOrigin::App).await
    }

    /// Re-authenticates the unlocked device's PDS OAuth session in the
    /// browser when its refresh token expired or was revoked, keeping the
    /// device's keys, identity, and trust store intact.
    pub async fn reauthorize(&self, listener: Arc<dyn SignInListener>) -> Result<()> {
        let generation = self.lock_generation();
        let (did, plc, identifier, identity) = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(locked)?;
            let session = unlocked
                .contents
                .session
                .as_ref()
                .ok_or_else(|| DernError::new("keyring has no PDS session"))?;
            (
                unlocked.engine.identity().did.clone(),
                session.plc.clone(),
                session.identifier.clone(),
                unlocked.engine.identity().clone(),
            )
        };
        if self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .is_none()
        {
            return Err(locked());
        }

        let xrpc = Xrpc::new();
        let resolver = Arc::new(PlcResolver::new(&plc));
        let loopback = Loopback::bind()?;
        let hint = (!identifier.is_empty() && !identifier.starts_with("did:"))
            .then_some(identifier.as_str());
        let auth = oauth::authorize(
            &xrpc,
            resolver.as_ref(),
            &did,
            hint,
            loopback.redirect_uri(),
        )
        .await
        .map_err(|e| DernError::new(format!("starting OAuth sign-in: {e}")))?;
        let (manual_rx, pending_guard) = self.register_pending_oauth(&loopback, auth.state())?;
        listener.open_sign_in(auth.url().to_owned());
        let query = loopback
            .wait_with_manual(auth.state(), SIGN_IN_TIMEOUT, Some(manual_rx))
            .await?;
        drop(pending_guard);
        let grant = auth.complete(&xrpc, &query).await?;
        if grant.did != did {
            return Err(DernError::new(format!(
                "signed in as {}, not {did}",
                grant.did
            )));
        }

        let current_protection = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        let contents = self
            .store_reauthorized_oauth(current_protection, &did, grant.clone())
            .await?;
        let session = Session::oauth(Xrpc::new(), grant, Some(self.grant_sink()))
            .map_err(|e| DernError::new(format!("resuming the OAuth session: {e}")))?;
        let net = AtprotoNetwork::new(session, resolver);
        let store = self.store(&contents).await?;
        let engine = Arc::new(
            Engine::new(net, store, SystemClock, identity).with_evaluator(Arc::new(CueEvaluator)),
        );
        self.finish_reauthorize(generation, &did, engine, contents)
            .await
    }

    /// Seals the keyring with `protection` from now on, for example to move
    /// from a passphrase to a Keystore-held key. Needs the app unlocked and
    /// the `current` passphrase or device key, which must open the keyring:
    /// being unlocked alone does not let anyone replace the unlock secret.
    pub async fn change_protection(
        &self,
        current: Protection,
        protection: Protection,
    ) -> Result<()> {
        let current = Zeroizing::new(current);
        let protection = Zeroizing::new(protection);
        let guard = self.unlocked_guard().await;
        let active_did = guard
            .as_ref()
            .ok_or_else(locked)?
            .engine
            .identity()
            .did
            .clone();
        let path = self.keyring_path();
        if !path.exists() {
            return Err(locked());
        }
        let current_protector = current.protector()?;
        let new_protector = protection.protector()?;
        self.check_unlock_secret(&current, move || {
            // Rekeying opens the keyring with the protector it was given, so
            // a wrong current secret fails here before anything is written.
            Keyring::new(&path, current_protector).rekey(&new_protector, |contents| {
                contents.sync_active_profile();
                if has_identity_for(contents, &active_did) {
                    Ok(())
                } else {
                    Err(dern_core::Error::NotAuthorized(
                        "re-authentication failed: active account profile missing from keyring"
                            .into(),
                    ))
                }
            })
        })
        .await?;
        *self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))? = Some(protection);
        Ok(())
    }

    /// [`Self::change_protection`] authorised by `reauth`, a
    /// [`ReauthScope::ChangeProtection`] ticket, instead of the current
    /// passphrase or device key: the keyring is re-sealed from the
    /// protection this unlocked session holds. The presence key and the
    /// session policy stay sealed in it.
    pub async fn change_protection_with_reauth(
        &self,
        reauth: ReauthTicket,
        protection: Protection,
    ) -> Result<()> {
        let protection = Zeroizing::new(protection);
        let new_protector = protection.protector()?;
        let engine = self
            .redeem_reauth(&reauth, dern_session::reauth::ReauthScope::ChangeProtection)
            .await?;
        // Held to the end, so no lock runs between the re-seal and keeping
        // the new protection.
        let guard = self.unlocked_guard().await;
        let active_did = guard
            .as_ref()
            .ok_or_else(locked)?
            .engine
            .identity()
            .did
            .clone();
        if active_did != engine.identity().did {
            return Err(account_changed());
        }
        let current = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        let path = self.keyring_path();
        let current_protector = current.protector()?;
        drop(current);
        tokio::task::spawn_blocking(move || {
            Keyring::new(&path, current_protector).rekey(&new_protector, |contents| {
                contents.sync_active_profile();
                if has_identity_for(contents, &active_did) {
                    Ok(())
                } else {
                    Err(dern_core::Error::NotAuthorized(
                        "re-authentication failed: active account profile missing from keyring"
                            .into(),
                    ))
                }
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring task failed: {e}")))??;
        *self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))? = Some(protection);
        drop(guard);
        Ok(())
    }

    /// Forgets the unlocked keys. The keyring stays on disk. Runs the lock
    /// fan-out described at [`DernClient::lock_with_reason`], with
    /// [`LockReason::Explicit`].
    pub async fn lock(&self) {
        self.lock_for(dern_session::LockReason::Explicit).await;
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
        let generation = self.lock_generation();
        let protection = Zeroizing::new(protection);
        let ticket = ticket.as_deref().map(PairingTicket::decode).transpose()?;
        let (_, contents) = self.fresh_keyring(&protection).await?;
        let fresh_device = contents.profiles().is_empty() && contents.identity.is_none();
        let net = self.sign_in(&handle, listener.as_ref()).await?;
        let did = net.did().to_owned();
        if contents.profile(&did).is_some_and(|p| p.identity.is_some()) {
            return Err(DernError::new(
                "this account is already set up on this device",
            ));
        }
        if let Some(t) = &ticket
            && let Some(hint) = &t.did_hint
            && hint != &did
        {
            return Err(DernError::new(format!(
                "pairing ticket is for {hint}, not {did}"
            )));
        }
        let store = self.store(&contents).await?;
        let session = session_config(&net, &handle).await;

        let hooks = JoinerUi {
            client: self,
            store: &store,
            keyring_path: self.keyring_path(),
            protection: &protection,
            session: &session,
            expected_did: &did,
            listener: Arc::clone(&listener),
            fresh_device,
            db_key: &contents.db_key,
        };

        let outcome = async {
            let ticket = ticket.unwrap_or_else(|| {
                let t = PairingTicket::generate().with_did_hint(&did);
                listener.show_ticket((*t.encode()).clone());
                t
            });
            let machine = Joiner::new(JoinerContext {
                secret: ticket.secret.clone(),
                expected_did: did.clone(),
                keys: DeviceKeys::generate(),
                name: device_name,
                kind: DeviceKind::Full,
            });
            let mailbox: Arc<dyn dern_core::ports::PairingMailbox> = Arc::new(net.clone());
            let mut channel =
                MailboxChannel::open_shared(mailbox, &ticket.secret, PairingRole::Joiner).await?;
            drive_joiner(machine, &mut channel, &hooks).await
        }
        .await;

        match outcome {
            Ok(_) => {
                drop(store);
                let path = self.keyring_path();
                let protector = protection.protector()?;
                let loaded =
                    tokio::task::spawn_blocking(move || Keyring::new(&path, protector).load())
                        .await
                        .map_err(|e| DernError::new(format!("keyring load task failed: {e}")))??;
                // A fresh device's set-up survives a lock; adding an account
                // to an unlocked device does not.
                let generation = (!fresh_device).then_some(generation);
                self.activate(loaded, protection, generation).await
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The account and device the app is unlocked as.
    pub async fn account(&self) -> Result<AccountInfo> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(account_info(unlocked.engine.identity()))
    }

    /// Lists all account profiles enrolled in this device's keyring.
    pub async fn list_accounts(&self) -> Result<Vec<AccountProfileSummary>> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        let mut contents = unlocked.contents.clone();
        contents.sync_active_profile();
        let active_did = contents.active_did.as_deref();
        Ok(contents
            .profiles()
            .values()
            .map(|p| AccountProfileSummary {
                label: p.label.clone(),
                did: p.did.clone(),
                handle: p
                    .session
                    .as_ref()
                    .map(|s| s.identifier.clone())
                    .filter(|h| !h.is_empty()),
                device_id: p.identity.as_ref().map(|i| i.device.id().to_string()),
                device_name: p.identity.as_ref().map(|i| i.name.clone()),
                active: active_did == Some(p.did.as_str()),
            })
            .collect())
    }

    /// Switches the active account profile to `did`, persisting the change in
    /// the keyring and rebuilding the active engine.
    pub async fn switch_account(&self, did: String) -> Result<AccountInfo> {
        let generation = self.lock_generation();
        {
            let guard = self.unlocked_guard().await;
            if guard.is_none() {
                return Err(locked());
            }
        }
        let current_protection = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        let path = self.keyring_path();
        let protector = current_protection.protector()?;
        let updated = tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector).update(|contents| {
                contents.sync_active_profile();
                contents.switch_profile(&did)?;
                contents.state.require_active()?;
                if contents.identity.is_none() {
                    return Err(dern_core::Error::Protocol(
                        "account profile has no device identity".into(),
                    ));
                }
                if contents.session.is_none() {
                    return Err(dern_core::Error::Protocol(
                        "account profile has no PDS session".into(),
                    ));
                }
                Ok(contents.clone())
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring update task failed: {e}")))??;
        self.activate(updated, current_protection, Some(generation))
            .await
    }

    /// Searches the encrypted local Turso item index across all synced vaults
    /// by case-insensitive substring (`name`, `kind`, `username`, `tags`, `urls`).
    pub async fn search_items(&self, query: String) -> Result<Vec<SearchItemSummary>> {
        let engine = self.engine().await?;
        let hits = engine.local_search(&query).await?;
        Ok(hits
            .into_iter()
            .map(|m| SearchItemSummary {
                vault: m.vault.to_string(),
                item_id: m.item_id.clone(),
                name: m.name.clone(),
                kind: m.kind.as_str().to_owned(),
                tags: m.tags.clone(),
                urls: m.urls.clone(),
                favorite: m.favorite,
                archived: m.archived,
                trashed: m.trashed,
                has_totp: m.has_totp,
                username: m.username.clone(),
                card_ending: m.card_ending.clone(),
                updated_at: m.updated_at,
            })
            .collect())
    }

    /// This account's trust anchor, for others to check before sharing.
    pub async fn trust_anchor(&self) -> Result<String> {
        let engine = self.engine().await?;
        Ok(engine.trust_anchor().await?.to_string())
    }

    /// This account's devices (active and revoked, with vouch lineage).
    pub async fn devices(&self) -> Result<Vec<DeviceSummary>> {
        let engine = self.engine().await?;
        let me = engine.identity().device.id();
        let account = engine.devices().await?;
        let mut out = Vec::with_capacity(account.devices.len() + account.revoked.len());
        for (id, d) in &account.devices {
            let issuer_id = d.issuer.as_ref().map(ToString::to_string);
            let issuer_name = d.issuer.as_ref().and_then(|iss| {
                account
                    .devices
                    .get(iss)
                    .or_else(|| account.revoked_devices.get(iss))
                    .map(|parent| parent.name.clone())
            });
            out.push(DeviceSummary {
                id: id.to_string(),
                name: d.name.clone(),
                kind: d.kind.as_str().to_owned(),
                this_device: *id == me,
                issuer_id,
                issuer_name,
                revoked: false,
            });
        }
        for id in &account.revoked {
            let d = account.revoked_devices.get(id);
            let issuer_id = d
                .and_then(|dev| dev.issuer.as_ref())
                .map(ToString::to_string);
            let issuer_name = d.and_then(|dev| dev.issuer.as_ref()).and_then(|iss| {
                account
                    .devices
                    .get(iss)
                    .or_else(|| account.revoked_devices.get(iss))
                    .map(|parent| parent.name.clone())
            });
            out.push(DeviceSummary {
                id: id.to_string(),
                name: d.map_or_else(|| id.to_string(), |dev| dev.name.clone()),
                kind: d.map_or_else(|| "full".into(), |dev| dev.kind.as_str().to_owned()),
                this_device: false,
                issuer_id,
                issuer_name,
                revoked: true,
            });
        }
        Ok(out)
    }

    /// Previews which devices would be revoked via vouch cascade before
    /// revoking `device_id`.
    pub async fn preview_revoke_device(&self, device_id: String) -> Result<RevokePreview> {
        let engine = self.engine().await?;
        let me = engine.identity().device.id();
        let did = engine.identity().did.clone();
        let target = DeviceId(device_id);
        let records = engine.account_records(&did).await?;
        let pinned = engine.trust().pinned_root(&did).await?;
        let remembered = engine.trust().revocations(&did).await?;
        let before = VerifiedAccount::verify(&did, &records, pinned.as_ref(), &remembered)?;
        let target_dev = before
            .devices
            .get(&target)
            .ok_or_else(|| DernError::new(format!("active device {target} not found")))?;
        let mut simulated = remembered;
        simulated.insert(target.clone());
        let after = VerifiedAccount::verify(&did, &records, pinned.as_ref(), &simulated)?;
        let would_revoke_this_device = !after.devices.contains_key(&me);
        let cascade_revoked = before
            .devices
            .iter()
            .filter(|(id, _)| **id != target && !after.devices.contains_key(*id))
            .map(|(id, d)| {
                let issuer_name = d.issuer.as_ref().and_then(|iss| {
                    before
                        .devices
                        .get(iss)
                        .or_else(|| before.revoked_devices.get(iss))
                        .map(|p| p.name.clone())
                });
                DeviceSummary {
                    id: id.to_string(),
                    name: d.name.clone(),
                    kind: d.kind.as_str().to_owned(),
                    this_device: *id == me,
                    issuer_id: d.issuer.as_ref().map(ToString::to_string),
                    issuer_name,
                    revoked: false,
                }
            })
            .collect();
        Ok(RevokePreview {
            target_id: target.to_string(),
            target_name: target_dev.name.clone(),
            cascade_revoked,
            would_revoke_this_device,
        })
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
        let view = engine.local_items(&VaultRef::parse(&vault)?).await?;
        Ok(view
            .items()
            .values()
            .copied()
            .map(summary_of_view_item)
            .collect())
    }

    /// One item, decrypted. A shared item's link is followed. Also opens
    /// archived and trashed items by name or item ID.
    pub async fn item(&self, vault: String, name: String) -> Result<ItemDetail> {
        let started = self.lock_generation.start();
        let detail = self.item_detail(&vault, &name).await;
        self.release(started, detail).await
    }

    /// Inventories all Dern public repo records, owned vault spaces, pairing
    /// spaces, and own records inside shared spaces on the active account's PDS
    /// without modifying or deleting anything.
    pub async fn preview_purge_pds(&self) -> Result<PdsPurgeSummary> {
        let engine = self.engine().await?;
        preview_purge_pds_with_network(engine.network()).await
    }

    /// Permanently deletes all Dern public repo records, owned vault spaces,
    /// pairing spaces, and own records in shared spaces for the active
    /// account on its PDS after verifying `confirm_did` matches the account
    /// DID and that `protection` (the current passphrase or device key) opens
    /// the local keyring, revokes its OAuth session best-effort, and
    /// optionally clears the local keyring profile and Turso database
    /// (`wipe_local = true`).
    pub async fn purge_pds_and_reset(
        &self,
        confirm_did: String,
        protection: Protection,
        wipe_local: bool,
    ) -> Result<PdsPurgeSummary> {
        let protection = Zeroizing::new(protection);
        // The purge cannot be undone, so the unlocked state alone is not
        // enough: the holder must prove they know the unlock secret.
        let engine = self.reauthenticate(&protection).await?;
        self.purge_pds_and_reset_authorized(engine, &confirm_did, wipe_local)
            .await
    }

    /// [`Self::purge_pds_and_reset`] authorised by `reauth`, a
    /// [`ReauthScope::Purge`] ticket, instead of the unlock secret. The
    /// typed `confirm_did` is still checked.
    pub async fn purge_pds_and_reset_with_reauth(
        &self,
        confirm_did: String,
        reauth: ReauthTicket,
        wipe_local: bool,
    ) -> Result<PdsPurgeSummary> {
        let engine = self
            .redeem_reauth(&reauth, dern_session::reauth::ReauthScope::Purge)
            .await?;
        self.purge_pds_and_reset_authorized(engine, &confirm_did, wipe_local)
            .await
    }

    /// Runs OAuth sign-in for `handle` without requiring a local keyring,
    /// inventories all Dern PDS records and spaces, caches the temporary OAuth
    /// session for confirmation reuse (bounded by [`PENDING_PURGE_TTL`]), and
    /// returns the preview summary.
    pub async fn preview_purge_pds_with_sign_in(
        &self,
        handle: String,
        listener: Arc<dyn SignInListener>,
    ) -> Result<PdsPurgeSummary> {
        self.preview_purge_pds_with_sign_in_using(
            Xrpc::new(),
            Arc::new(PlcResolver::new(PLC)),
            handle,
            listener,
        )
        .await
    }

    /// Reuses a valid pending preview OAuth session for `confirm_did` (or runs
    /// OAuth sign-in for `handle` without requiring a local keyring), verifies
    /// `confirm_did` matches the signed-in DID, permanently deletes all Dern PDS
    /// records and owned spaces, revokes the temporary OAuth grant, and leaves
    /// any uninitialized local store clean.
    pub async fn purge_pds_with_sign_in(
        &self,
        handle: String,
        confirm_did: String,
        listener: Arc<dyn SignInListener>,
    ) -> Result<PdsPurgeSummary> {
        self.purge_pds_with_sign_in_using(
            Xrpc::new(),
            Arc::new(PlcResolver::new(PLC)),
            handle,
            confirm_did,
            listener,
        )
        .await
    }
}

async fn revoke_with_account(
    engine: &MobileEngine,
    account: &dern_core::keys::AccountKeys,
    device_id: &str,
) -> Result<RevokeDeviceResult> {
    let before = engine.devices().await?;
    let target = DeviceId(device_id.to_owned());
    let outcome = engine.revoke_device(account, &target).await?;
    let after = engine.devices().await?;
    let cascade_revoked_ids: Vec<String> = before
        .devices
        .keys()
        .filter(|id| **id != target && !after.devices.contains_key(*id))
        .map(ToString::to_string)
        .collect();
    Ok(RevokeDeviceResult {
        rotated_vaults: outcome.rotated.into_iter().map(|v| v.to_string()).collect(),
        failed_vaults: outcome
            .failed
            .into_iter()
            .map(|(v, reason)| format!("{v}: {reason}"))
            .collect(),
        cascade_revoked_ids,
    })
}

impl DernClient {
    /// [`Self::reauthorize`]'s final commit: checks lock and active account consistency.
    async fn finish_reauthorize(
        &self,
        generation: u64,
        did: &str,
        engine: Arc<MobileEngine>,
        contents: KeyringContents,
    ) -> Result<()> {
        let mut guard = self.unlocked_guard().await;
        if guard.is_none() || self.lock_generation() != generation {
            return Err(locked());
        }
        let current_did = guard
            .as_ref()
            .map_or_default(|u| u.engine.identity().did.as_str());
        let ring_did_matches = contents.active_did.as_deref() == Some(did)
            || (contents.active_did.is_none()
                && contents.identity.as_ref().is_some_and(|id| id.did == did));
        if current_did != did || !ring_did_matches {
            return Err(account_changed());
        }
        *guard = Some(Unlocked { engine, contents });
        Ok(())
    }

    async fn store_reauthorized_oauth(
        &self,
        current_protection: Zeroizing<Protection>,
        did: &str,
        grant: OAuthGrant,
    ) -> Result<KeyringContents> {
        let path = self.keyring_path();
        let protector = current_protection.protector()?;
        let new_oauth = from_grant(&grant);
        let did_for_ring = did.to_owned();
        tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector).update(|contents| {
                contents.sync_active_profile();
                if let Some(profile) = contents.profiles.get_mut(&did_for_ring) {
                    let session = profile.session.as_mut().ok_or_else(|| {
                        dern_core::Error::Protocol("keyring has no PDS session".into())
                    })?;
                    session.oauth = Some(new_oauth);
                    if contents.active_did.as_deref() == Some(did_for_ring.as_str()) {
                        contents.sync_active_profile();
                    }
                    return Ok(contents.clone());
                }
                let session = contents.session.as_mut().ok_or_else(|| {
                    dern_core::Error::Protocol("keyring has no PDS session".into())
                })?;
                session.oauth = Some(new_oauth);
                contents.sync_active_profile();
                Ok(contents.clone())
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring update task failed: {e}")))?
        .map_err(DernError::from)
    }

    /// [`DernClient::item`] without the generation guard.
    async fn item_detail(&self, vault: &str, name: &str) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        Self::item_detail_in(&engine, vault, name).await
    }

    /// [`Self::item_detail`] read from `engine`, so a caller that needs
    /// the account the item came from holds the same engine.
    async fn item_detail_in(engine: &MobileEngine, vault: &str, name: &str) -> Result<ItemDetail> {
        let vref = VaultRef::parse(vault)?;
        let view = engine.local_items(&vref).await?;
        // An id finds its own item, never another that shows under its name.
        let link = dern_core::item::ItemType::LINK;
        let by_id = view.latest.get(name).filter(|item| {
            let kind = &item.plaintext.kind;
            item.plaintext.is_active() && (!kind.is_internal() || kind.as_str() == link)
        });
        if let Some(vi) = by_id.or_else(|| view.item(name).ok()) {
            if vi.plaintext.kind.as_str() == link {
                let resolved = engine.local_item(&vref, &vi.record.item_id).await?;
                let target_view = engine.local_items(&resolved.vault).await?;
                let target = target_view.item_by_id(&resolved.item_id)?;
                return active_item_detail(&resolved.vault, &target_view, target);
            }
            return active_item_detail(&view.vault, &view, vi);
        }
        let vi = items::find_item_including_archived_trashed(&view, name)
            .ok_or_else(|| DernError::new(format!("item {name:?} not found")))?;
        Ok(detail_of_view_item(
            &view.vault,
            vi,
            &serde_json::Value::Null,
        ))
    }

    fn keyring_path(&self) -> PathBuf {
        self.home.join("keyring.json")
    }

    fn keyring(&self, protection: &Protection) -> Result<Keyring<AnyProtector>> {
        Ok(Keyring::new(self.keyring_path(), protection.protector()?))
    }

    /// The keyring for a device being set up. When no profile has been
    /// enrolled yet, resets an abandoned `Pairing` state to `Fresh` and
    /// discards any stale unkeyed store. When existing profiles are present,
    /// preserves the shared database key and existing accounts. Opening an
    /// existing keyring with the secret the caller gave counts against the
    /// same wrong-attempt limit as unlocking.
    async fn fresh_keyring(
        &self,
        protection: &Protection,
    ) -> Result<(Keyring<AnyProtector>, KeyringContents)> {
        let ring = self.keyring(protection)?;
        let path = self.keyring_path();
        let protector = protection.protector()?;
        let mut contents = self
            .check_unlock_secret(protection, move || Keyring::new(&path, protector).load())
            .await?;
        contents.sync_active_profile();
        if contents.profiles().is_empty() && contents.identity.is_none() {
            if contents.state == DeviceState::Pairing {
                contents.state = contents.state.handle(DeviceEvent::PairingFailed)?.0;
            }
            // A trust store from an abandoned attempt may be sealed under a key
            // that was never saved: start this one with an empty store.
            TursoTrustStore::discard(&self.home.join("dern.db"))?;
        }
        Ok((ring, contents))
    }

    async fn store(&self, contents: &KeyringContents) -> Result<TursoTrustStore> {
        Ok(TursoTrustStore::open(&self.home.join("dern.db"), &contents.db_key).await?)
    }

    /// Runs `open`, which opens the keyring with `secret`, a secret the user
    /// gave, under the persisted wrong-attempt limit: it refuses while a wait
    /// from earlier wrong passphrases runs, counts a passphrase that fails to
    /// decrypt the keyring, and clears the count when a secret succeeds.
    ///
    /// A device key is neither held back nor counted. It is 32 random bytes
    /// the platform releases only after its own biometric or screen-lock
    /// check, which the platform limits, so it cannot be guessed; letting it
    /// through means wrong passphrases typed by someone else never lock the
    /// owner out of biometric unlock.
    async fn check_unlock_secret<T: Send + 'static>(
        &self,
        secret: &Protection,
        open: impl FnOnce() -> dern_core::Result<T> + Send + 'static,
    ) -> Result<T> {
        let counted = matches!(secret, Protection::Passphrase { .. });
        let _one_at_a_time = self.unlock_attempts.lock().await;
        let attempts = unlock_attempts::UnlockAttempts::new(&self.home);
        let wait = if counted {
            attempts.wait_remaining(unlock_attempts::Moment::now(SystemClock.now()))
        } else {
            0
        };
        if wait > 0 {
            return Err(DernError::new(format!(
                "too many wrong attempts; try again in {wait} seconds"
            )));
        }
        let opened = tokio::task::spawn_blocking(open)
            .await
            .map_err(|e| DernError::new(format!("keyring task failed: {e}")))?;
        match opened {
            Ok(value) => {
                attempts.reset();
                Ok(value)
            }
            Err(e @ dern_core::Error::Decrypt(_)) if counted => {
                attempts.record_failure(unlock_attempts::Moment::now(SystemClock.now()));
                Err(e.into())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// A client with no unlocked state, enforcing `session` when it has
    /// one.
    fn build(home: String, session: Option<Arc<session::Session>>) -> Self {
        Self {
            home: PathBuf::from(home),
            unlocked: Mutex::new(None),
            draft_saves: Mutex::new(()),
            publishing: Mutex::new(()),
            recovery_operation: Mutex::new(()),
            protection: Arc::new(std::sync::Mutex::new(None)),
            pending_oauth: Arc::new(PendingOAuthSlot::default()),
            pending_purge: Mutex::new(None),
            lock_generation: Generation::new(),
            unlock_attempts: Mutex::new(()),
            session,
            lock_listener: std::sync::Mutex::new(None),
            lock_signal: tokio::sync::Notify::new(),
            clipboard_sink: std::sync::Mutex::new(None),
            clipboard: Mutex::new(clipboard::ClipboardState::new()),
            reauth_tickets: std::sync::Mutex::new(dern_session::reauth::Tickets::new()),
            autofill_overrides: std::sync::Mutex::new(fill::OverrideLog::default()),
            icons: std::sync::Mutex::new(icons::IconCache::new()),
            passkey_transfer: Arc::default(),
            #[cfg(feature = "test-support")]
            release_hook: std::sync::Mutex::new(None),
        }
    }

    /// The current lock generation, read by a flow before it starts work
    /// that ends in [`Self::activate`].
    fn lock_generation(&self) -> u64 {
        self.lock_generation.start().value()
    }

    /// Forgets the autofill override records; every lock does this.
    fn clear_autofill_overrides(&self) {
        self.autofill_overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// Whether no [`Self::lock`] has run since `generation` was read.
    pub(crate) fn unlocked_since(&self, generation: u64) -> bool {
        self.lock_generation() == generation
    }

    /// `result`, a secret or an error about one, unless a lock ran since
    /// `started` was taken: then it is dropped (a zeroizing value is wiped)
    /// and the call fails with the locked error instead, so no secret, and
    /// no error that says something about one, leaves after a lock.
    pub(crate) async fn release<T>(
        &self,
        started: dern_session::Guard,
        result: Result<T>,
    ) -> Result<T> {
        #[cfg(feature = "test-support")]
        {
            let hook = self
                .release_hook
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if let Some(hook) = hook {
                hook().await;
            }
        }
        match self.lock_generation.check(started, result) {
            Ok(result) => result,
            Err(dern_session::Locked) => Err(locked()),
        }
    }

    /// The unlocked state, after the lazy deadline check: when the session's
    /// deadline has passed, this locks (running the fan-out) and returns the
    /// locked state. Every read of the unlocked state goes through here, so
    /// a process that wakes past its deadline (Doze, the Android freezer,
    /// iOS suspension) cannot use the session even when no timer ran.
    pub(crate) async fn unlocked_guard(&self) -> tokio::sync::MutexGuard<'_, Option<Unlocked>> {
        let guard = self.unlocked.lock().await;
        let Some(session) = &self.session else {
            return guard;
        };
        match session.poll() {
            dern_session::Decision::LockNow(reason) => {
                self.lock_holding(guard, reason).await;
                self.unlocked.lock().await
            }
            dern_session::Decision::Locked | dern_session::Decision::Deadline(_) => guard,
        }
    }

    /// Locks for `reason`; see [`DernClient::lock_with_reason`].
    pub(crate) async fn lock_for(&self, reason: dern_session::LockReason) {
        let guard = self.unlocked.lock().await;
        self.lock_holding(guard, reason).await;
    }

    /// The lock fan-out, given the held `unlocked` mutex. In order:
    /// 1. bump the generation, so no flow that started before publishes
    ///    an unlock or returns a secret;
    /// 2. drop the engine, the in-memory protection and every outstanding
    ///    re-authentication challenge and ticket;
    /// 3. cancel a pending OAuth sign-in (only on a client made with
    ///    [`DernClient::with_session`]), revoke a pending PDS purge session,
    ///    and resolve every blocked set-up or sponsor approval as refused;
    /// 4. wipe a live secret clip, before the purge revoke's network
    ///    round trip;
    /// 5. release every mutex, then call the lock listener.
    ///
    /// Received passkeys that wait for a vault stay, with a countdown to
    /// their wipe: see [`passkey_transfer`].
    ///
    /// A legacy client keeps a pending sign-in across a lock: the Flutter
    /// app locks on every screen-off, also while set-up, re-authorization or
    /// the purge sign-in waits in the browser, and cancels a sign-in itself
    /// only from its cancel buttons. Cancelling it here would end those
    /// flows on a screen-off, which they have always survived.
    pub(crate) async fn lock_holding(
        &self,
        mut unlocked: tokio::sync::MutexGuard<'_, Option<Unlocked>>,
        reason: dern_session::LockReason,
    ) {
        self.lock_generation.bump();
        *unlocked = None;
        if let Ok(mut guard) = self.protection.lock() {
            *guard = None;
        }
        self.reauth_tickets().clear();
        // After the bump, so an icon fetch that started before it is not
        // cached after it, and a fill that started before it records no
        // override after it.
        self.icon_cache().clear();
        self.clear_autofill_overrides();
        self.passkey_transfer
            .locked(reason, self.transfer_clock().now().boot);
        if let Some(session) = &self.session {
            session.locked();
        }
        drop(unlocked);
        if self.session.is_some() {
            self.cancel_pending_oauth();
        }
        self.lock_signal.notify_waiters();
        let pending_purge = self.pending_purge.lock().await.take();
        // Wipe a live secret clip before the network round trip below.
        self.wipe_clipboard_on_lock().await;
        if let Some(pending) = pending_purge {
            let _ = pending.net.session().revoke().await;
        }
        let listener = self
            .lock_listener
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(listener) = listener {
            let reason = LockReason::from(reason);
            // A worker thread that may block, with no Rust lock held, so
            // the listener may call back into the client.
            let _ = tokio::task::spawn_blocking(move || listener.on_locked(reason)).await;
        }
    }

    /// Asks the user to approve with `ask`, which blocks, unless a lock runs
    /// first: a lock while it waits resolves it as refused at once, and an
    /// approval that arrives after a lock never counts. `generation` is the
    /// lock generation the flow started at.
    pub(crate) async fn wait_for_approval(
        &self,
        generation: u64,
        ask: impl FnOnce() -> bool + Send + 'static,
    ) -> bool {
        // Enforce any expired session deadline first; during initial set-up
        // the client is not unlocked yet, so only a lock since `generation`
        // (not `guard.is_none()`) refuses approval here.
        drop(self.unlocked_guard().await);
        let lock_ran = self.lock_signal.notified();
        tokio::pin!(lock_ran);
        // Registered before the generation check, so a lock between the
        // two still wakes it.
        lock_ran.as_mut().enable();
        if !self.unlocked_since(generation) {
            return false;
        }
        let approval = tokio::task::spawn_blocking(ask);
        let approved = tokio::select! {
            () = &mut lock_ran => false,
            approved = approval => approved.unwrap_or(false) && self.unlocked_since(generation),
        };
        if !approved {
            return false;
        }
        drop(self.unlocked_guard().await);
        self.unlocked_since(generation)
    }

    /// [`DernClient::unlock`] from `origin`.
    pub(crate) async fn unlock_with_origin(
        &self,
        protection: Protection,
        origin: UnlockOrigin,
    ) -> Result<AccountInfo> {
        // A session whose deadline passed unnoticed locks first, running
        // the fan-out, rather than being silently replaced.
        drop(self.unlocked_guard().await);
        let generation = self.lock_generation();
        let protection = Zeroizing::new(protection);
        let path = self.keyring_path();
        let protector = protection.protector()?;
        let contents = self
            .check_unlock_secret(&protection, move || Keyring::new(&path, protector).load())
            .await?;
        if contents.identity.is_none() {
            return Err(DernError::new(
                "this device is not set up yet; pair it or recover it first",
            ));
        }
        self.activate_from(contents, protection, Some(generation), origin)
            .await
    }

    /// Builds the engine for an enrolled keyring and keeps it, unless
    /// [`Self::lock`] ran since the caller read `generation`. Setting up a
    /// fresh device passes `None`: it had nothing unlocked to lock, so a lock
    /// while it signs in (a screen turned off during the browser step) must
    /// not undo the enrollment it just finished.
    async fn activate(
        &self,
        contents: KeyringContents,
        protection: Zeroizing<Protection>,
        generation: Option<u64>,
    ) -> Result<AccountInfo> {
        self.activate_from(contents, protection, generation, UnlockOrigin::App)
            .await
    }

    /// [`Self::activate`] for an unlock from `origin`. On a client with a
    /// session, the session starts (or, for the main app, continues) under
    /// the policy the keyring holds.
    async fn activate_from(
        &self,
        mut contents: KeyringContents,
        protection: Zeroizing<Protection>,
        generation: Option<u64>,
        origin: UnlockOrigin,
    ) -> Result<AccountInfo> {
        contents.sync_active_profile();
        contents.state.require_active()?;
        let identity = contents
            .identity
            .clone()
            .ok_or_else(|| DernError::new("keyring has no identity"))?;
        let session = contents
            .session
            .clone()
            .ok_or_else(|| DernError::new("keyring has no PDS session"))?;
        let net = self.network(&session)?;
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
        // Publish protection only once every check and store open succeeds so a
        // failed activation never retains protection material in memory. Hold
        // the `unlocked` mutex from the generation check through the publish,
        // so a lock that ran while this flow worked is never undone.
        let mut unlocked = self.unlocked.lock().await;
        if generation.is_some_and(|started| self.lock_generation() != started) {
            contents.zeroize();
            return Err(locked());
        }
        let policy = self
            .session
            .as_ref()
            .map(|session| session.policy_or_default(contents.session_policy));
        *self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))? = Some(protection);
        *unlocked = Some(Unlocked { engine, contents });
        if let (Some(session), Some(policy)) = (&self.session, policy) {
            let origin = session.origin(origin).into();
            let decision = session.decide(|machine, now| match machine.set_policy(policy, now) {
                dern_session::Decision::LockNow(reason) => dern_session::Decision::LockNow(reason),
                _ => machine.unlocked(origin, now),
            });
            if let dern_session::Decision::LockNow(reason) = decision {
                self.lock_holding(unlocked, reason).await;
                return Err(locked());
            }
        }
        self.passkey_transfer
            .unlocked(self.transfer_clock().now().boot);
        Ok(info)
    }

    async fn engine(&self) -> Result<Arc<MobileEngine>> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        debug_assert!(unlocked.contents.identity.is_some());
        Ok(Arc::clone(&unlocked.engine))
    }

    pub(crate) async fn authorize_export(
        &self,
        format: ExportFormat,
        protection: Protection,
        acknowledged_risk: bool,
    ) -> Result<(ExportAuthorization, u64, Arc<MobileEngine>)> {
        let protection = Zeroizing::new(protection);
        self.engine().await?;
        if !acknowledged_risk {
            return Err(dern_core::Error::NotAuthorized(format!(
                "{format} export requires explicit risk acknowledgement"
            ))
            .into());
        }
        let engine = self.reauthenticate(&protection).await?;
        let now = SystemClock.now();
        let auth = ExportAuthorization::new(format, acknowledged_risk, now, now)?;
        Ok((auth, now, engine))
    }

    /// The PDS purge and optional local reset of
    /// [`DernClient::purge_pds_and_reset`], once re-authenticated.
    /// It purges the account of `engine`, the one the re-authentication
    /// was for.
    async fn purge_pds_and_reset_authorized(
        &self,
        engine: Arc<MobileEngine>,
        confirm_did: &str,
        wipe_local: bool,
    ) -> Result<PdsPurgeSummary> {
        let me = engine.identity().did.clone();
        let summary = purge_pds_with_network(engine.network(), confirm_did).await?;
        let _ = engine.network().session().revoke().await;
        drop(engine);
        if wipe_local {
            self.wipe_local_account(&me).await?;
        }
        Ok(summary)
    }

    /// The export authorisation for `format` from `reauth`, an
    /// [`ReauthScope::Export`] ticket whose challenge recorded the user's
    /// risk acknowledgement. The ticket is spent whatever the outcome.
    pub(crate) async fn authorize_export_with_reauth(
        &self,
        format: ExportFormat,
        reauth: &ReauthTicket,
    ) -> Result<(ExportAuthorization, u64, Arc<MobileEngine>)> {
        let engine = self.redeem_acknowledged_export(reauth).await?;
        let now = SystemClock.now();
        let auth = ExportAuthorization::new(format, true, now, now)?;
        Ok((auth, now, engine))
    }

    /// Checks that `protection` opens the stored keyring and that the keyring
    /// holds the active account, as fresh proof that the person holding the
    /// unlocked app knows its unlock secret. Returns the engine of the
    /// account it checked, which the operation it authorises runs on.
    pub(crate) async fn reauthenticate(
        &self,
        protection: &Protection,
    ) -> Result<Arc<MobileEngine>> {
        let engine = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(locked)?;
            Arc::clone(&unlocked.engine)
        };
        let active_did = engine.identity().did.clone();
        let path = self.keyring_path();
        if !path.exists() {
            return Err(dern_core::Error::NotAuthorized(
                "re-authentication requires an initialized local keyring".into(),
            )
            .into());
        }
        let protector = protection.protector()?;
        let mut contents = self
            .check_unlock_secret(protection, move || Keyring::new(&path, protector).load())
            .await?;
        contents.sync_active_profile();
        let has_active_profile = has_identity_for(&contents, &active_did);
        contents.zeroize();
        if !has_active_profile {
            return Err(dern_core::Error::NotAuthorized(
                "re-authentication failed: active account profile missing from keyring".into(),
            )
            .into());
        }
        Ok(engine)
    }

    async fn wipe_local_account(&self, did: &str) -> Result<()> {
        let current_protection = {
            let mut prot_guard = self
                .protection
                .lock()
                .map_err(|_| DernError::new("protection lock poisoned"))?;
            prot_guard.take()
        };
        // Drop the unlocked engine (and its Turso connection) before removing database files.
        if self.session.is_some() {
            // A client that owns its session tells its listener, like every
            // other lock; the fan-out also wipes a live secret clip.
            let guard = self.unlocked.lock().await;
            self.lock_holding(guard, dern_session::LockReason::Purge)
                .await;
        } else {
            // This ends the unlocked session as a lock does: bump the
            // generation under the `unlocked` mutex so a flow started before
            // it, such as a copy, cannot publish after, and wipe a live
            // secret clip.
            {
                let mut unlocked = self.unlocked.lock().await;
                self.lock_generation.bump();
                *unlocked = None;
                self.reauth_tickets().clear();
                // The wiped account's site list and override records go
                // with it, as on any lock.
                self.icon_cache().clear();
                self.clear_autofill_overrides();
                self.discard_received_passkeys();
            }
            self.wipe_clipboard_on_lock().await;
        }

        let keyring_path = self.keyring_path();
        let mut discard_db = true;
        if keyring_path.exists()
            && let Some(prot) = current_protection
        {
            let path = keyring_path.clone();
            let protector = prot.protector()?;
            let target_did = did.to_owned();
            let remaining_profiles = tokio::task::spawn_blocking(move || {
                let mut empty = false;
                Keyring::new(&path, protector).update(|contents| {
                    contents.sync_active_profile();
                    let _ = contents.remove_profile(&target_did);
                    if contents
                        .identity
                        .as_ref()
                        .is_some_and(|id| id.did == target_did)
                    {
                        contents.identity = None;
                        contents.session = None;
                        contents.state = DeviceState::Fresh;
                    }
                    empty = contents.profiles().is_empty() && contents.identity.is_none();
                    Ok(())
                })?;
                Ok::<bool, dern_core::Error>(!empty)
            })
            .await
            .map_err(|e| DernError::new(format!("keyring wipe task failed: {e}")))??;

            if remaining_profiles {
                discard_db = false;
            } else {
                remove_file_if_exists(&keyring_path)?;
                let mut lock_os = keyring_path.as_os_str().to_owned();
                lock_os.push(".lock");
                remove_file_if_exists(&PathBuf::from(lock_os))?;
            }
        } else if keyring_path.exists() {
            remove_file_if_exists(&keyring_path)?;
            let mut lock_os = keyring_path.as_os_str().to_owned();
            lock_os.push(".lock");
            remove_file_if_exists(&PathBuf::from(lock_os))?;
        }

        if discard_db {
            TursoTrustStore::discard(&self.home.join("dern.db"))?;
        }
        Ok(())
    }

    /// Resumes the stored session without network I/O; tokens refresh lazily
    /// on the first network call and rotated grants persist via `grant_sink`.
    fn network(&self, session: &SessionConfig) -> Result<AtprotoNetwork> {
        let o = session.oauth.as_ref().ok_or_else(|| {
            DernError::new("the app signs in with OAuth only; set the device up again")
        })?;
        let s = Session::oauth(Xrpc::new(), to_grant(o), Some(self.grant_sink()))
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
        Arc::new(move |grant: OAuthGrant| {
            let path = path.clone();
            let protection = Arc::clone(&protection);
            Box::pin(async move {
                let current = protection
                    .lock()
                    .map_err(|_| dern_core::Error::port("keyring", "protection lock poisoned"))?
                    .clone()
                    .ok_or_else(|| dern_core::Error::port("keyring", "keyring is locked"))?;
                let protector = current
                    .protector()
                    .map_err(|e| dern_core::Error::port("keyring", e.to_string()))?;
                tokio::task::spawn_blocking(move || {
                    Keyring::new(&path, protector).update(|contents| {
                        contents.sync_active_profile();
                        if let Some(stored) =
                            contents.session.as_mut().and_then(|s| s.oauth.as_mut())
                            && stored.did == grant.did
                        {
                            *stored = from_grant(&grant);
                        } else if let Some(profile) = contents.profiles.get_mut(&grant.did)
                            && let Some(stored) =
                                profile.session.as_mut().and_then(|s| s.oauth.as_mut())
                            && stored.did == grant.did
                        {
                            *stored = from_grant(&grant);
                        }
                        Ok(())
                    })
                })
                .await
                .map_err(|e| dern_core::Error::port("keyring", format!("task failed: {e}")))??;
                Ok(())
            })
        })
    }

    fn register_pending_oauth(
        &self,
        loopback: &Loopback,
        state: &str,
    ) -> Result<(
        tokio::sync::oneshot::Receiver<ManualCallback>,
        PendingOAuthGuard,
    )> {
        self.pending_oauth.register(loopback, state)
    }

    async fn sign_in(&self, handle: &str, listener: &dyn SetupListener) -> Result<AtprotoNetwork> {
        sign_in_with(
            Xrpc::new(),
            Arc::new(PlcResolver::new(PLC)),
            handle,
            None,
            Some(&self.pending_oauth),
            |url| listener.open_sign_in(url),
        )
        .await
    }

    async fn sign_in_only_with(
        &self,
        xrpc: Xrpc,
        resolver: Arc<dyn DidResolver>,
        handle: &str,
        listener: &dyn SignInListener,
        expected_confirm_did: Option<&str>,
    ) -> Result<AtprotoNetwork> {
        sign_in_with(
            xrpc,
            resolver,
            handle,
            expected_confirm_did,
            Some(&self.pending_oauth),
            |url| listener.open_sign_in(url),
        )
        .await
    }

    async fn preview_purge_pds_with_sign_in_using(
        &self,
        xrpc: Xrpc,
        resolver: Arc<dyn DidResolver>,
        handle: String,
        listener: Arc<dyn SignInListener>,
    ) -> Result<PdsPurgeSummary> {
        if let Some(prev) = self.pending_purge.lock().await.take() {
            let _ = prev.net.session().revoke().await;
        }
        let net = self
            .sign_in_only_with(xrpc, resolver, &handle, listener.as_ref(), None)
            .await?;
        match preview_purge_pds_with_network(&net).await {
            Ok(summary) => {
                let prev = self
                    .pending_purge
                    .lock()
                    .await
                    .replace(PendingPurgeSession {
                        did: summary.did.clone(),
                        net,
                        expires_at: std::time::Instant::now() + PENDING_PURGE_TTL,
                    });
                if let Some(old) = prev {
                    let _ = old.net.session().revoke().await;
                }
                Ok(summary)
            }
            Err(e) => {
                let _ = net.session().revoke().await;
                Err(e)
            }
        }
    }

    async fn purge_pds_with_sign_in_using(
        &self,
        xrpc: Xrpc,
        resolver: Arc<dyn DidResolver>,
        handle: String,
        confirm_did: String,
        listener: Arc<dyn SignInListener>,
    ) -> Result<PdsPurgeSummary> {
        let trimmed_did = confirm_did.trim();
        if trimmed_did.is_empty() {
            return Err(DernError::new(
                "type the account DID to confirm PDS deletion",
            ));
        }
        let net = match self.pending_purge.lock().await.take() {
            Some(cached)
                if cached.did == trimmed_did && cached.expires_at > std::time::Instant::now() =>
            {
                cached.net
            }
            Some(stale) => {
                let _ = stale.net.session().revoke().await;
                self.sign_in_only_with(
                    xrpc,
                    resolver,
                    &handle,
                    listener.as_ref(),
                    Some(&confirm_did),
                )
                .await?
            }
            None => {
                self.sign_in_only_with(
                    xrpc,
                    resolver,
                    &handle,
                    listener.as_ref(),
                    Some(&confirm_did),
                )
                .await?
            }
        };
        let res = purge_pds_with_network(&net, &confirm_did).await;
        let _ = net.session().revoke().await;
        if res.is_ok() && self.unlocked.lock().await.is_none() && !self.keyring_path().exists() {
            let _ = TursoTrustStore::discard(&self.home.join("dern.db"));
        }
        res
    }
}

const UNREVEALABLE_PLACEHOLDER: &str = "unrevealable";

/// The detail of an active item. The vault's config sees items by name, so one
/// that another of the same name hides has no derived fields of its own.
fn active_item_detail(vault: &VaultRef, view: &VaultView, item: &ViewItem) -> Result<ItemDetail> {
    let shown = view.item(&item.plaintext.name)?;
    if shown.record.item_id == item.record.item_id {
        item_detail_from_sanitized(vault, view, item)
    } else {
        Ok(detail_of_view_item(vault, item, &serde_json::Value::Null))
    }
}

fn item_detail_from_sanitized(
    vault: &VaultRef,
    view: &VaultView,
    vi: &ViewItem,
) -> Result<ItemDetail> {
    let pt = &vi.plaintext;
    let (evaluated, unrevealable) = evaluate_view_sanitized(view, &pt.name)?;
    let fields = fields_of_checked(pt.kind.as_str(), &pt.fields, &evaluated, &unrevealable)?;
    Ok(ItemDetail {
        item_id: vi.record.item_id.clone(),
        name: pt.name.clone(),
        kind: pt.kind.as_str().to_owned(),
        vault: vault.to_string(),
        version: vi.record.version,
        fields,
        notes: pt.notes.clone(),
        needs_rotation: pt.needs_rotation,
        tags: pt.tags.clone(),
        favorite: pt.favorite,
        archived: pt.archived,
        trashed: pt.is_trashed(),
        urls: items::url_entries_of(&pt.urls),
        sections: items::section_entries_of(&pt.sections),
        attachments: items::attachment_summaries_of(&pt.attachments),
        created_at: pt.created_at,
        updated_at: pt.updated_at,
        deleted_at: pt.deleted_at,
    })
}

fn evaluate_view_sanitized(
    view: &VaultView,
    target_name: &str,
) -> Result<(serde_json::Value, Vec<Zeroizing<String>>)> {
    use dern_core::schema::ItemData;
    use std::collections::{BTreeMap, BTreeSet};

    let Some(cfg) = MobileEngine::config_of(view) else {
        return Ok((serde_json::Value::Null, Vec::new()));
    };
    dern_core::schema::validate_module(&cfg.module)?;
    let mut unrevealable = Vec::new();
    let mut items: BTreeMap<String, ItemData> = BTreeMap::new();
    for (name, view_item) in view.items() {
        if view_item.plaintext.kind.is_internal() {
            continue;
        }
        let kind = view_item.plaintext.kind.as_str();
        let mut fields = view_item.plaintext.fields.clone();
        for (field, value) in &mut fields {
            if dern_session::fields::is_unrevealable(kind, field) && !value.is_empty() {
                unrevealable.push(Zeroizing::new(std::mem::replace(
                    value,
                    UNREVEALABLE_PLACEHOLDER.to_owned(),
                )));
            }
        }
        items.insert(
            (*name).to_owned(),
            ItemData {
                kind: view_item.plaintext.kind.clone(),
                fields,
            },
        );
    }
    let mut protected: BTreeSet<String> = view
        .items()
        .into_iter()
        .filter(|(_, item)| !item.plaintext.kind.is_internal() && view.is_owner_authored(item))
        .map(|(name, _)| (*name).to_owned())
        .collect();
    protected.insert(target_name.to_owned());
    let (evaluated, _) = dern_core::schema::Evaluator::evaluate_isolated(
        &CueEvaluator,
        &cfg.module,
        &items,
        &protected,
    )?;
    let value = evaluated
        .items
        .get(target_name)
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    Ok((value, unrevealable))
}

/// The stored fields, then the fields the item's type derived, as
/// evaluated. An unrevealable field (such as a passkey's private key) is
/// omitted from both and rejected if a derived value ever contains one.
fn fields_of_checked(
    kind: &str,
    stored: &std::collections::BTreeMap<String, String>,
    value: &serde_json::Value,
    unrevealable: &[Zeroizing<String>],
) -> Result<Vec<ItemField>> {
    let mut out: Vec<ItemField> = stored
        .iter()
        .filter(|(key, _)| !dern_session::fields::is_unrevealable(kind, key))
        .map(|(key, value)| ItemField {
            key: key.clone(),
            value: value.clone(),
            derived: false,
        })
        .collect();
    if let serde_json::Value::Object(evaluated) = value {
        for (key, v) in evaluated {
            if stored.contains_key(key) || dern_session::fields::is_unrevealable(kind, key) {
                continue;
            }
            let rendered = match v {
                serde_json::Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if unrevealable
                .iter()
                .any(|secret| rendered.contains(secret.as_str()))
            {
                return Err(DernError::new(
                    "derived field attempted to disclose an unrevealable private key",
                ));
            }
            out.push(ItemField {
                key: key.clone(),
                value: rendered,
                derived: true,
            });
        }
    }
    Ok(out)
}

fn fields_of(
    kind: &str,
    stored: &std::collections::BTreeMap<String, String>,
    value: &serde_json::Value,
) -> Vec<ItemField> {
    fields_of_checked(kind, stored, value, &[]).unwrap_or_default()
}

pub(crate) fn summary_of_view_item(i: &ViewItem) -> ItemSummary {
    let pt = &i.plaintext;
    ItemSummary {
        item_id: i.record.item_id.clone(),
        name: pt.name.clone(),
        kind: pt.kind.as_str().to_owned(),
        needs_rotation: pt.needs_rotation,
        tags: pt.tags.clone(),
        favorite: pt.favorite,
        archived: pt.archived,
        trashed: pt.is_trashed(),
        has_totp: pt.has_totp(),
        has_passkey: pt.has_passkey(),
        username: pt.username().map(ToOwned::to_owned),
        card_ending: pt.card_ending(),
        updated_at: pt.updated_at,
        deleted_at: pt.deleted_at,
    }
}

pub(crate) fn detail_of_view_item(
    vault: &VaultRef,
    i: &ViewItem,
    evaluated: &serde_json::Value,
) -> ItemDetail {
    let pt = &i.plaintext;
    ItemDetail {
        item_id: i.record.item_id.clone(),
        name: pt.name.clone(),
        kind: pt.kind.as_str().to_owned(),
        vault: vault.to_string(),
        version: i.record.version,
        fields: fields_of(pt.kind.as_str(), &pt.fields, evaluated),
        notes: pt.notes.clone(),
        needs_rotation: pt.needs_rotation,
        tags: pt.tags.clone(),
        favorite: pt.favorite,
        archived: pt.archived,
        trashed: pt.is_trashed(),
        urls: items::url_entries_of(&pt.urls),
        sections: items::section_entries_of(&pt.sections),
        attachments: items::attachment_summaries_of(&pt.attachments),
        created_at: pt.created_at,
        updated_at: pt.updated_at,
        deleted_at: pt.deleted_at,
    }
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

/// Whether `contents` holds a device identity for the account `did`.
fn has_identity_for(contents: &KeyringContents, did: &str) -> bool {
    contents.profile(did).is_some_and(|p| p.identity.is_some())
        || contents.identity.as_ref().is_some_and(|id| id.did == did)
}

/// The error a ticket-authorised call returns when the active account
/// changed after its ticket was spent.
fn account_changed() -> DernError {
    DernError::new("the active account changed during re-authentication; try again")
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

fn default_profile_label(session: Option<&SessionConfig>, is_first: bool) -> String {
    session
        .map(|s| s.identifier.as_str())
        .filter(|s| !s.is_empty())
        .map_or_else(
            || {
                if is_first {
                    "Personal".to_owned()
                } else {
                    "Account".to_owned()
                }
            },
            str::to_owned,
        )
}

fn sat_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn summary_from_plan(plan: PdsPurgePlan) -> PdsPurgeSummary {
    let public_record_count = sat_u32(plan.total_public_records());
    let space_record_count = sat_u32(plan.own_space_record_count);
    PdsPurgeSummary {
        did: plan.did,
        public_record_count,
        owned_vault_spaces: plan.owned_vault_spaces,
        pairing_spaces: plan.pairing_spaces,
        shared_vault_spaces: plan.shared_vault_spaces,
        space_record_count,
    }
}

fn summary_from_report(report: PdsPurgeReport) -> PdsPurgeSummary {
    PdsPurgeSummary {
        did: report.did,
        public_record_count: sat_u32(report.deleted_public_records),
        owned_vault_spaces: report.deleted_vault_spaces,
        pairing_spaces: report.deleted_pairing_spaces,
        shared_vault_spaces: report.skipped_shared_spaces,
        space_record_count: sat_u32(report.deleted_space_records),
    }
}

fn remove_file_if_exists(path: &std::path::Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(DernError::new(format!("removing {}: {e}", path.display()))),
    }
}

/// Inventories all Dern records and spaces on `net`'s PDS without deleting
/// anything.
pub(crate) async fn preview_purge_pds_with_network(
    net: &AtprotoNetwork,
) -> Result<PdsPurgeSummary> {
    let plan = net.plan_purge_pds().await?;
    Ok(summary_from_plan(plan))
}

/// Verifies `confirm_did` matches `net.did()` and permanently deletes all Dern
/// public records and owned spaces on `net`'s PDS.
pub(crate) async fn purge_pds_with_network(
    net: &AtprotoNetwork,
    confirm_did: &str,
) -> Result<PdsPurgeSummary> {
    let me = net.did();
    if confirm_did.trim() != me {
        return Err(DernError::new(format!(
            "confirmation DID does not match account DID ({me})"
        )));
    }
    let report = net.purge_all_dern_records().await?;
    Ok(summary_from_report(report))
}

async fn sign_in_with(
    xrpc: Xrpc,
    resolver: Arc<dyn DidResolver>,
    handle: &str,
    expected_confirm_did: Option<&str>,
    pending_oauth: Option<&Arc<PendingOAuthSlot>>,
    open_sign_in: impl FnOnce(String),
) -> Result<AtprotoNetwork> {
    let handle = handle.trim().trim_start_matches('@');
    if handle.is_empty() {
        return Err(DernError::new("enter a handle or DID"));
    }
    let did = resolve_identity(&xrpc, resolver.as_ref(), None, handle)
        .await
        .map_err(|e| DernError::new(format!("resolving {handle}: {e}")))?;
    if let Some(confirm) = expected_confirm_did
        && confirm.trim() != did
    {
        return Err(DernError::new(format!(
            "confirmation DID does not match {handle} ({did})"
        )));
    }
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
    let (manual_rx, pending_guard) = match pending_oauth {
        Some(slot) => {
            let (rx, guard) = slot.register(&loopback, auth.state())?;
            (Some(rx), Some(guard))
        }
        None => (None, None),
    };
    open_sign_in(auth.url().to_owned());
    let query = loopback
        .wait_with_manual(auth.state(), SIGN_IN_TIMEOUT, manual_rx)
        .await?;
    drop(pending_guard);
    let grant = auth.complete(&xrpc, &query).await?;
    let session = Session::oauth(xrpc, grant, None)?;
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

/// Adds a newly set-up account to the keyring as it is on disk now. The
/// sign-in and the prompts took their time since it was first read, and a newer
/// sign-in or setting may have been stored meanwhile. On a `fresh` device
/// `db_key` is the key its new trust store was opened with.
fn add_new_profile(
    stored: &mut KeyringContents,
    profile: AccountProfile,
    fresh: bool,
    db_key: SymmetricKey,
) -> dern_core::Result<KeyringContents> {
    stored.sync_active_profile();
    if stored.profiles().is_empty() && stored.identity.is_none() {
        stored.db_key = db_key;
    } else if fresh {
        return Err(dern_core::Error::Protocol(
            "another account was set up here meanwhile; try again".into(),
        ));
    }
    let did = profile.did.clone();
    if stored.profile(&did).is_some_and(|p| p.identity.is_some()) {
        return Err(dern_core::Error::Protocol(
            "this account is already set up on this device".into(),
        ));
    }
    stored.add_profile(profile)?;
    stored.switch_profile(&did)?;
    Ok(stored.clone())
}

struct JoinerUi<'a> {
    client: &'a DernClient,
    store: &'a TursoTrustStore,
    keyring_path: PathBuf,
    protection: &'a Protection,
    session: &'a SessionConfig,
    expected_did: &'a str,
    listener: Arc<dyn SetupListener>,
    fresh_device: bool,
    /// The key `store` was opened with, for a fresh device's keyring. The
    /// keyring is only written once the device is enrolled, so a set-up that
    /// fails leaves none behind.
    db_key: &'a SymmetricKey,
}

#[async_trait]
impl JoinerHooks for JoinerUi<'_> {
    async fn approve(&self, sas: &str) -> bool {
        let listener = Arc::clone(&self.listener);
        let code = sas.to_owned();
        // A lock while the code is on screen refuses it; a lock before it
        // was shown (a screen-off during the browser sign-in) does not stop
        // a fresh device's set-up.
        let generation = self.client.lock_generation();
        self.client
            .wait_for_approval(generation, move || listener.approve_pairing_code(code))
            .await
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
            .await?;

        let path = self.keyring_path.clone();
        let protector = self
            .protection
            .protector()
            .map_err(|e| dern_core::Error::port("keyring", e.to_string()))?;
        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::BeginPairing)?
            .0
            .handle(DeviceEvent::Paired {
                did: identity.did.clone(),
                device: identity.device.id(),
            })?
            .0;
        let profile = AccountProfile::new(
            default_profile_label(Some(self.session), self.fresh_device),
            identity.did.clone(),
            Some(identity.clone()),
            next_state,
            Some(self.session.clone()),
        );
        let (fresh, db_key) = (self.fresh_device, self.db_key.clone());
        tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector)
                .update(|stored| add_new_profile(stored, profile, fresh, db_key).map(|_| ()))
        })
        .await
        .map_err(|e| dern_core::Error::port("keyring", format!("task failed: {e}")))??;
        Ok(())
    }
}

fn to_grant(o: &OAuthSession) -> OAuthGrant {
    OAuthGrant {
        did: o.did.clone(),
        pds: o.pds.clone(),
        issuer: o.issuer.clone(),
        token_endpoint: o.token_endpoint.clone(),
        revocation_endpoint: o.revocation_endpoint.clone(),
        client_id: o.client_id.clone(),
        dpop_key: o.dpop_key.clone(),
        refresh_token: o.refresh_token.clone(),
        access_token: o.access_token.clone(),
        expires_at: o.expires_at,
    }
}

fn from_grant(g: &OAuthGrant) -> OAuthSession {
    OAuthSession {
        did: g.did.clone(),
        pds: g.pds.clone(),
        issuer: g.issuer.clone(),
        token_endpoint: g.token_endpoint.clone(),
        revocation_endpoint: g.revocation_endpoint.clone(),
        client_id: g.client_id.clone(),
        dpop_key: g.dpop_key.clone(),
        refresh_token: g.refresh_token.clone(),
        access_token: g.access_token.clone(),
        expires_at: g.expires_at,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;
    use dern_core::ports::VaultTransport as _;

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
    async fn wrong_passphrases_make_later_unlocks_wait() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let ring = client.keyring(&pass("pass")).unwrap();
        ring.save(&ring.load().unwrap()).unwrap();
        for _ in 0..unlock_attempts::FREE_ATTEMPTS {
            let err = client.unlock(pass("guess")).await.unwrap_err();
            assert!(!err.to_string().contains("too many wrong attempts"));
        }
        // Even the right passphrase waits now, and a new client for the same
        // directory (an app restart) keeps the count.
        let err = client.unlock(pass("pass")).await.unwrap_err();
        assert!(err.to_string().contains("too many wrong attempts"), "{err}");
        let restarted = DernClient::new(dir.path().to_string_lossy().into_owned());
        let err = restarted.unlock(pass("pass")).await.unwrap_err();
        assert!(err.to_string().contains("too many wrong attempts"), "{err}");
    }

    #[tokio::test]
    async fn wrong_attempts_never_hold_back_a_device_key() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let key = Protection::DeviceKey { key: vec![9; 32] };
        let ring = client.keyring(&key).unwrap();
        ring.save(&ring.load().unwrap()).unwrap();
        // Wrong device keys are not counted.
        for _ in 0..=unlock_attempts::FREE_ATTEMPTS {
            let wrong = Protection::DeviceKey { key: vec![8; 32] };
            let err = client.unlock(wrong).await.unwrap_err();
            assert!(
                !err.to_string().contains("too many wrong attempts"),
                "{err}"
            );
        }
        // A wait left by wrong passphrases does not hold back the key the
        // platform releases after its biometric check, which clears it.
        let attempts = unlock_attempts::UnlockAttempts::new(dir.path());
        let now = unlock_attempts::Moment::now(SystemClock.now());
        for _ in 0..unlock_attempts::FREE_ATTEMPTS {
            attempts.record_failure(now);
        }
        assert!(attempts.wait_remaining(now) > 0);
        let err = client.unlock(key).await.unwrap_err();
        assert!(err.to_string().contains("not set up"), "{err}");
        assert_eq!(attempts.wait_remaining(now), 0);
    }

    #[tokio::test]
    async fn wrong_passphrases_at_set_up_count_like_unlocks() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let ring = client.keyring(&pass("pass")).unwrap();
        ring.save(&ring.load().unwrap()).unwrap();
        // Pairing and passkey set-up open the existing keyring with the
        // secret they are given, before any network call: each wrong one
        // counts, and once the limit is reached they wait like unlock does.
        for _ in 0..unlock_attempts::FREE_ATTEMPTS {
            let Err(err) = client.fresh_keyring(&pass("guess")).await else {
                panic!("a wrong passphrase opened the keyring");
            };
            assert!(!err.to_string().contains("too many wrong attempts"));
        }
        let Err(err) = client.fresh_keyring(&pass("pass")).await else {
            panic!("set-up skipped the wait");
        };
        assert!(err.to_string().contains("too many wrong attempts"), "{err}");
        let err = client.unlock(pass("pass")).await.unwrap_err();
        assert!(err.to_string().contains("too many wrong attempts"), "{err}");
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
        let (_, contents) = client.fresh_keyring(&pass("pass")).await.unwrap();
        assert_eq!(contents.state, DeviceState::Fresh);
        assert!(client.fresh_keyring(&pass("wrong")).await.is_err());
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
        let (_, contents) = client.fresh_keyring(&pass("pass")).await.unwrap();
        assert!(client.store(&contents).await.is_ok());
    }

    #[tokio::test]
    async fn the_keyring_says_which_protection_opens_it() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let key = |byte| Protection::DeviceKey {
            key: vec![byte; 32],
        };
        assert!(!client.keyring_opens_with(key(9)).await, "no keyring yet");
        let ring = client.keyring(&key(9)).unwrap();
        ring.save(&ring.load().unwrap()).unwrap();
        assert!(client.keyring_opens_with(key(9)).await);
        assert!(!client.keyring_opens_with(key(8)).await);
        assert!(!client.keyring_opens_with(pass("pass")).await);
    }

    /// A set-up can outlast a sign-in renewal of another account: adding the
    /// new one must not write back what the keyring held before.
    #[test]
    fn a_new_account_joins_the_keyring_as_it_is_now() {
        let profile = |did: &str, pds: &str| {
            let identity = LocalIdentity {
                did: did.into(),
                device: DeviceKeys::generate(),
                kind: DeviceKind::Full,
                name: "phone".into(),
                account: None,
            };
            AccountProfile::new(
                did,
                did,
                Some(identity),
                DeviceState::Fresh,
                Some(SessionConfig {
                    pds: pds.into(),
                    identifier: did.into(),
                    password: String::new(),
                    plc: PLC.into(),
                    oauth: None,
                }),
            )
        };
        let store_key = SymmetricKey::generate();
        let mut stored = KeyringContents::fresh();
        let first = profile("did:plc:a", "https://new.example");
        add_new_profile(&mut stored, first.clone(), true, store_key.clone()).unwrap();
        assert_eq!(
            stored.db_key, store_key,
            "a fresh keyring takes the store's key"
        );

        let other_key = SymmetricKey::generate();
        let second = profile("did:plc:b", "https://b.example");
        assert!(
            add_new_profile(&mut stored, second.clone(), true, other_key.clone()).is_err(),
            "a device set up meanwhile is not replaced"
        );
        add_new_profile(&mut stored, second, false, other_key.clone()).unwrap();
        assert_eq!(stored.db_key, store_key, "an existing store keeps its key");
        assert_eq!(
            stored
                .profile("did:plc:a")
                .unwrap()
                .session
                .as_ref()
                .unwrap()
                .pds,
            "https://new.example"
        );
        assert!(add_new_profile(&mut stored, first, false, other_key).is_err());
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
        assert!(client.fresh_keyring(&key).await.is_ok());
        assert!(
            client
                .fresh_keyring(&Protection::DeviceKey { key: vec![8; 32] })
                .await
                .is_err()
        );
        assert!(client.fresh_keyring(&pass("pass")).await.is_err());
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // one keyring through unlock, rekey, lock and stale activation
    async fn offline_unlock_succeeds_without_network_and_failed_activate_does_not_leak_protection()
    {
        use dern_core::cert;
        use dern_core::keys::AccountKeys;
        use dern_core::records::RootRecord;

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let did = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
        let device = DeviceKeys::generate();
        let account = AccountKeys::generate();
        let root: RootRecord = cert::sign_root(did, &account, 1);

        let mut contents = client.keyring(&pass("pass")).unwrap().load().unwrap();
        contents.state = contents
            .state
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: device.id(),
            })
            .unwrap()
            .0;
        contents.identity = Some(LocalIdentity {
            did: did.into(),
            device: device.clone(),
            kind: DeviceKind::Full,
            name: "phone".into(),
            account: None,
        });
        contents.session = Some(SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.example".into(),
            password: String::new(),
            plc: PLC.into(),
            oauth: Some(OAuthSession {
                did: did.into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "rt-1".into(),
                access_token: None,
                expires_at: None,
            }),
        });
        let store = client.store(&contents).await.unwrap();
        store
            .pin_root(did, &VerifyingKey::from_bytes(&root.root_key).unwrap())
            .await
            .unwrap();
        drop(store);
        client
            .keyring(&pass("pass"))
            .unwrap()
            .save(&contents)
            .unwrap();

        // Offline unlock must succeed without hitting https://pds.example.
        let info = client.unlock(pass("pass")).await.unwrap();
        assert_eq!(info.did, did);
        assert_eq!(client.status().await, DeviceStatus::Unlocked);

        // Changing protection needs the current secret, not just the
        // unlocked state: a wrong current passphrase leaves the keyring as it was.
        let new_key = Protection::DeviceKey { key: vec![7; 32] };
        assert!(
            client
                .change_protection(pass("attacker guess"), pass("attacker"))
                .await
                .is_err()
        );
        assert!(
            client
                .change_protection(new_key.clone(), pass("attacker"))
                .await
                .is_err(),
            "a device key cannot open a passphrase-sealed keyring"
        );
        assert_eq!(
            client.unlock_method().unwrap(),
            Some(UnlockMethod::Passphrase)
        );
        assert!(client.keyring(&pass("pass")).unwrap().load().is_ok());

        // Switching protection via Keyring::rekey works with the current secret.
        client
            .change_protection(pass("pass"), new_key.clone())
            .await
            .unwrap();
        assert_eq!(
            client.unlock_method().unwrap(),
            Some(UnlockMethod::DeviceKey)
        );

        // Grant sink updates the rekeyed keyring atomically.
        let sink = client.grant_sink();
        sink(OAuthGrant {
            did: did.into(),
            pds: "https://pds.example".into(),
            issuer: "https://pds.example".into(),
            token_endpoint: "https://pds.example/oauth/token".into(),
            revocation_endpoint: None,
            client_id: "http://localhost".into(),
            dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
            refresh_token: "rt-2".into(),
            access_token: Some("at-2".into()),
            expires_at: Some(9_999_999_999),
        })
        .await
        .unwrap();
        let reloaded = client.keyring(&new_key).unwrap().load().unwrap();
        assert_eq!(
            reloaded
                .session
                .as_ref()
                .unwrap()
                .oauth
                .as_ref()
                .unwrap()
                .refresh_token,
            "rt-2"
        );

        lock_ends_add_device_session(&client).await;
        assert_eq!(client.status().await, DeviceStatus::Locked);
        assert!(client.protection.lock().unwrap().is_none());

        // An unlock or account switch that started before a lock must not
        // publish its unlocked state once that lock has run.
        let started_before_lock = client.lock_generation();
        client.lock().await;
        assert!(
            client
                .activate(
                    reloaded.clone(),
                    Zeroizing::new(new_key.clone()),
                    Some(started_before_lock),
                )
                .await
                .is_err()
        );
        assert_eq!(client.status().await, DeviceStatus::Locked);
        assert!(client.protection.lock().unwrap().is_none());
        client
            .activate(
                reloaded.clone(),
                Zeroizing::new(new_key.clone()),
                Some(client.lock_generation()),
            )
            .await
            .unwrap();
        assert_eq!(client.status().await, DeviceStatus::Unlocked);
        client.lock().await;

        // Setting up a fresh device finishes even when a lock, such as the
        // screen turning off during sign-in, ran while it worked.
        client.lock().await;
        client
            .activate(reloaded.clone(), Zeroizing::new(new_key.clone()), None)
            .await
            .unwrap();
        assert_eq!(client.status().await, DeviceStatus::Unlocked);
        client.lock().await;

        // Failed activation (e.g. mismatched DID) must not retain protection.
        let mut bad = reloaded;
        bad.session.as_mut().unwrap().oauth.as_mut().unwrap().did =
            "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".into();
        assert!(
            client
                .activate(bad, Zeroizing::new(new_key), Some(client.lock_generation()))
                .await
                .is_err()
        );
        assert!(client.protection.lock().unwrap().is_none());
    }

    #[test]
    fn expired_oauth_errors_map_to_session_expired() {
        let e1 = DernError::from(dern_core::Error::Port {
            port: "session-expired",
            detail: "expired".into(),
        });
        assert!(matches!(e1, DernError::SessionExpired { .. }));

        let e2 = DernError::from(dern_core::Error::NotAuthorized(
            "invalid_grant; the OAuth session has ended, sign in again with `dern login`".into(),
        ));
        assert!(matches!(e2, DernError::SessionExpired { .. }));

        let e3 = DernError::from(dern_core::Error::NotAuthorized("other".into()));
        assert!(matches!(e3, DernError::Failed { .. }));
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // end-to-end multi-account keyring + Turso search scenario
    async fn multi_account_list_switch_and_turso_search_items_work() {
        use dern_core::item::{ItemType, new_item_id};
        use dern_core::ports::IndexedItemMeta;

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let make_profile = |label: &str, did: &str, handle: &str| {
            let device = DeviceKeys::generate();
            let state = DeviceState::Fresh
                .handle(DeviceEvent::InitAccount {
                    did: did.into(),
                    device: device.id(),
                })
                .unwrap()
                .0;
            let identity = LocalIdentity {
                did: did.into(),
                device,
                kind: DeviceKind::Full,
                name: format!("{label}-phone"),
                account: None,
            };
            let session = SessionConfig {
                pds: "https://pds.example".into(),
                identifier: handle.into(),
                password: String::new(),
                plc: PLC.into(),
                oauth: Some(OAuthSession {
                    did: did.into(),
                    pds: "https://pds.example".into(),
                    issuer: "https://pds.example".into(),
                    token_endpoint: "https://pds.example/oauth/token".into(),
                    revocation_endpoint: None,
                    client_id: "http://localhost".into(),
                    dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                    refresh_token: format!("rt-{label}"),
                    access_token: None,
                    expires_at: None,
                }),
            };
            AccountProfile::new(label, did, Some(identity), state, Some(session))
        };

        let alice_did = "did:plc:aliceaaaaaaaaaaaaaaaaaaa";
        let bob_did = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";
        let mut contents = client.keyring(&pass("pass")).unwrap().load().unwrap();
        contents
            .add_profile(make_profile("Personal", alice_did, "alice.test"))
            .unwrap();
        contents
            .add_profile(make_profile("Work", bob_did, "bob.test"))
            .unwrap();

        let vault = VaultRef::parse(&format!(
            "at:space/{alice_did}/{}/personal",
            dern_core::nsid::VAULT_SPACE
        ))
        .unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            let active_item = IndexedItemMeta {
                vault: vault.clone(),
                item_id: new_item_id(),
                name: "GitHub Deploy".into(),
                kind: ItemType::parse("#Login").unwrap(),
                tags: vec!["infra".into()],
                urls: vec!["https://github.com/login".into()],
                favorite: true,
                archived: false,
                trashed: false,
                has_totp: true,
                username: Some("deploy-bot".into()),
                card_ending: None,
                updated_at: 100,
            };
            let archived_item = IndexedItemMeta {
                vault: vault.clone(),
                item_id: new_item_id(),
                name: "GitHub Legacy".into(),
                kind: ItemType::parse("#Login").unwrap(),
                tags: vec!["old".into()],
                urls: vec![],
                favorite: false,
                archived: true,
                trashed: false,
                has_totp: false,
                username: None,
                card_ending: None,
                updated_at: 90,
            };
            store
                .upsert_item_index(&vault, &[active_item, archived_item])
                .await
                .unwrap();
        }
        client
            .keyring(&pass("pass"))
            .unwrap()
            .save(&contents)
            .unwrap();

        let unlocked = client.unlock(pass("pass")).await.unwrap();
        assert_eq!(unlocked.did, alice_did);

        let profiles = client.list_accounts().await.unwrap();
        assert_eq!(profiles.len(), 2);
        let alice_prof = profiles.iter().find(|p| p.did == alice_did).unwrap();
        let bob_prof = profiles.iter().find(|p| p.did == bob_did).unwrap();
        assert!(alice_prof.active);
        assert!(!bob_prof.active);
        assert_eq!(alice_prof.handle.as_deref(), Some("alice.test"));
        assert_eq!(bob_prof.label, "Work");

        // Search backed by Turso `search_item_index` returns active hits only.
        let hits = client.search_items("github".into()).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, "GitHub Deploy");
        assert!(hits[0].favorite);
        assert!(hits[0].has_totp);
        assert_eq!(hits[0].username.as_deref(), Some("deploy-bot"));
        assert_eq!(
            client
                .search_items("deploy-bot".into())
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(client.search_items("infra".into()).await.unwrap().len(), 1);

        // Switching to missing DID fails without losing current active session.
        assert!(
            client
                .switch_account("did:plc:missing".into())
                .await
                .is_err()
        );
        assert_eq!(client.account().await.unwrap().did, alice_did);

        // Switching to Bob persists active profile and updates client identity.
        let switched = client.switch_account(bob_did.into()).await.unwrap();
        assert_eq!(switched.did, bob_did);
        assert_eq!(client.account().await.unwrap().did, bob_did);
        let after = client.list_accounts().await.unwrap();
        assert!(after.iter().find(|p| p.did == bob_did).unwrap().active);
        assert!(!after.iter().find(|p| p.did == alice_did).unwrap().active);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // full end-to-end vouch cascade, rich items, history, and outbox check
    async fn vouch_cascade_rich_items_and_outbox_work() {
        use dern_core::cert;
        use dern_core::item::{
            CustomField, CustomFieldKind, CustomSection, ItemType, UrlBinding, UrlMatchMode,
        };
        use dern_core::ports::memory::MemoryNetwork;
        use dern_core::ports::{Clock as _, SpacePolicy};
        use std::collections::BTreeMap;

        let dir = tempfile::tempdir().unwrap();
        let net = MemoryNetwork::new();
        let did = "did:plc:twoskdaliceaaaaaaaaaaaaa";
        let (eng1, sk1) = Engine::test_account(
            net.client(did, "alice.test"),
            TursoTrustStore::open(&dir.path().join("eng1.db"), &SymmetricKey::generate())
                .await
                .unwrap(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        let eng1 = eng1.with_evaluator(Arc::new(CueEvaluator));
        // Vouch device 2 from device 1, and device 3 from device 2.
        let acc_recs = net.identity_commit(did).records;
        let root_rec = acc_recs.root.clone().unwrap();
        let root_vk = dern_core::crypto::VerifyingKey::from_bytes(&root_rec.root_key).unwrap();
        let d2 = DeviceKeys::generate();
        let d3 = DeviceKeys::generate();
        let cert2 = cert::vouch_for_device(
            did,
            &root_vk,
            &eng1.identity().device,
            &d2.public(),
            "tablet",
            DeviceKind::Full,
            SystemClock.now(),
        )
        .unwrap();
        let cert3 = cert::vouch_for_device(
            did,
            &root_vk,
            &d2,
            &d3.public(),
            "watch",
            DeviceKind::Full,
            SystemClock.now(),
        )
        .unwrap();
        eng1.publish_device(&cert2).await.unwrap();
        eng1.publish_device(&cert3).await.unwrap();

        // Simulate vouch cascade: revoking tablet (d2) cascades to watch (d3).
        let all_recs = net.identity_commit(did).records;
        let pinned_vk = VerifyingKey::from_bytes(&root_rec.root_key).unwrap();
        let before = VerifiedAccount::verify(
            did,
            &all_recs,
            Some(&pinned_vk),
            &std::collections::BTreeSet::new(),
        )
        .unwrap();
        assert!(before.devices.contains_key(&d2.id()));
        assert!(before.devices.contains_key(&d3.id()));
        let mut sim_revoked = std::collections::BTreeSet::new();
        sim_revoked.insert(d2.id());
        let after_sim =
            VerifiedAccount::verify(did, &all_recs, Some(&pinned_vk), &sim_revoked).unwrap();
        assert!(!after_sim.devices.contains_key(&d2.id()));
        assert!(!after_sim.devices.contains_key(&d3.id()));

        let (eng_rec, failed) = Engine::test_recover(
            net.client(did, "alice.test"),
            TursoTrustStore::open(&dir.path().join("eng_rec.db"), &SymmetricKey::generate())
                .await
                .unwrap(),
            SystemClock,
            &sk1,
            "pixel-phone",
        )
        .await
        .unwrap();
        assert_eq!(failed, vec![]);

        // Populate rich item (v1 -> v2) + Passport identity + Trash/Archive in a vault.
        let eng_rec = eng_rec.with_evaluator(Arc::new(CueEvaluator));
        let vref = eng_rec
            .create_vault("Rich Vault", SpacePolicy::Members, None)
            .await
            .unwrap();
        eng_rec
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "Bank Login".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "old-secret-value-1".into()),
                    ]),
                    notes: Some("v1 notes".into()),
                    tags: vec!["finance".into()],
                    favorite: true,
                    archived: false,
                    urls: vec![UrlBinding {
                        url: "https://bank.example".into(),
                        mode: UrlMatchMode::Host,
                        label: Some("Web".into()),
                    }],
                    sections: vec![CustomSection {
                        title: "Support".into(),
                        fields: vec![CustomField {
                            label: "PIN".into(),
                            value: "8421".into(),
                            kind: CustomFieldKind::Concealed,
                        }],
                    }],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();
        eng_rec
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "Bank Login".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "new-secret-value-2".into()),
                    ]),
                    notes: Some("v2 notes".into()),
                    tags: vec!["finance".into(), "2fa".into()],
                    favorite: true,
                    archived: false,
                    urls: vec![],
                    sections: vec![],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();
        eng_rec
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "UK Passport".into(),
                    kind: ItemType::parse("#Passport").unwrap(),
                    fields: BTreeMap::from([
                        ("givenNames".into(), "Alice".into()),
                        ("surname".into(), "Example".into()),
                        ("number".into(), "555123456".into()),
                        ("country".into(), "GBR".into()),
                    ]),
                    notes: None,
                    tags: vec![],
                    favorite: false,
                    archived: false,
                    urls: vec![],
                    sections: vec![],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();
        eng_rec.trash_item(&vref, "UK Passport").await.unwrap();
        // A passkey item and a login with an attached passkey section, whose
        // private keys the app never sees and must never lose on a save.
        eng_rec
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "Example passkey".into(),
                    kind: ItemType::parse("#Passkey").unwrap(),
                    fields: BTreeMap::from([
                        ("rpId".into(), "example.com".into()),
                        ("userName".into(), "alice".into()),
                        ("credentialId".into(), "credential-item".into()),
                        ("privateKey".into(), "item-private-key".into()),
                    ]),
                    notes: None,
                    tags: vec![],
                    favorite: false,
                    archived: false,
                    urls: vec![],
                    sections: vec![],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();
        eng_rec
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "Forge login".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([("username".into(), "alice".into())]),
                    notes: None,
                    tags: vec![],
                    favorite: false,
                    archived: false,
                    urls: vec![],
                    sections: vec![CustomSection {
                        title: "Passkey".into(),
                        fields: vec![
                            CustomField {
                                label: "rpId".into(),
                                value: "forge.example".into(),
                                kind: CustomFieldKind::Text,
                            },
                            CustomField {
                                label: "credentialId".into(),
                                value: "credential-section".into(),
                                kind: CustomFieldKind::Text,
                            },
                            CustomField {
                                label: "privateKey".into(),
                                value: "section-private-key".into(),
                                kind: CustomFieldKind::Concealed,
                            },
                        ],
                    }],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();

        // Hydrate a DernClient with cached snapshot and exercise mobile APIs.
        let client = DernClient::new(dir.path().join("client").to_string_lossy().into_owned());
        let prot = pass("pass");
        let mut contents = client.keyring(&prot).unwrap().load().unwrap();
        let dev = eng_rec.identity().device.clone();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: dev.id(),
            })
            .unwrap()
            .0;
        let id = LocalIdentity {
            did: did.into(),
            device: dev,
            kind: DeviceKind::Full,
            name: "pixel-phone".into(),
            account: None,
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: PLC.into(),
            oauth: Some(OAuthSession {
                did: did.into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "rt-1".into(),
                access_token: None,
                expires_at: None,
            }),
        };
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(id),
                state,
                Some(session),
            ))
            .unwrap();
        contents.switch_profile(did).unwrap();
        let snap = net
            .client(did, "alice.test")
            .snapshot(&vref, None)
            .await
            .unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            store.pin_root(did, &pinned_vk).await.unwrap();
            store
                .commit_identity(did, &net.identity_commit(did))
                .await
                .unwrap();
            store.remember_vault(&vref).await.unwrap();
            store.cache_snapshot(&snap).await.unwrap();
        }
        client.keyring(&prot).unwrap().save(&contents).unwrap();
        client.unlock(prot).await.unwrap();

        let listed = client.items(vref.to_string()).await.unwrap();
        assert_eq!(listed.len(), 3);
        assert!(
            listed
                .iter()
                .find(|i| i.name == "Bank Login")
                .unwrap()
                .favorite
        );
        let trashed = client.trashed_items(vref.to_string()).await.unwrap();
        assert_eq!(trashed.len(), 1);
        assert_eq!(trashed[0].name, "UK Passport");

        let detail = client
            .item(vref.to_string(), "Bank Login".into())
            .await
            .unwrap();
        assert_eq!(detail.version, 2);
        assert_eq!(detail.tags, vec!["finance", "2fa"]);

        // Test offline write outbox queuing & dropping.
        let queued = client
            .queue_offline_write(
                vref.to_string(),
                Some(detail.item_id.clone()),
                None,
                "trash".into(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(queued.op_kind, "trash");
        assert_eq!(client.pending_writes(None).await.unwrap().len(), 1);
        client.drop_pending_write(queued.id).await.unwrap();
        assert_eq!(client.pending_writes(None).await.unwrap(), vec![]);

        saves_keep_passkey_private_keys(&client, &vref).await;
    }

    /// The input the app sends back after editing `detail`: everything it
    /// was shown, which leaves out passkey private keys.
    fn edited_input(detail: &ItemDetail, name: &str, tag: &str) -> RichItemInput {
        RichItemInput {
            name: name.into(),
            kind: detail.kind.clone(),
            fields: detail
                .fields
                .iter()
                .filter(|f| !f.derived)
                .cloned()
                .collect(),
            notes: detail.notes.clone(),
            tags: vec![tag.into()],
            favorite: detail.favorite,
            archived: detail.archived,
            urls: detail.urls.clone(),
            sections: detail.sections.clone(),
        }
    }

    /// The private keys an edit of a passkey item, or of a login with a
    /// passkey section, keeps on every save path the apps use: the outbox
    /// draft and the direct edit.
    async fn saves_keep_passkey_private_keys(client: &DernClient, vref: &VaultRef) {
        use dern_core::ports::OfflineWriteOp;

        let vault = vref.to_string();
        let passkey = client
            .item(vault.clone(), "Example passkey".into())
            .await
            .unwrap();
        let login = client
            .item(vault.clone(), "Forge login".into())
            .await
            .unwrap();
        for detail in [&passkey, &login] {
            assert!(detail.fields.iter().all(|f| f.key != "privateKey"));
            assert!(
                detail
                    .sections
                    .iter()
                    .flat_map(|s| &s.fields)
                    .all(|f| f.label != "privateKey")
            );
        }

        // Android saves every edit as an outbox draft. A new item never
        // replaces one that has its name, and an edit never replaces a
        // version the user has not seen.
        for edited in [None, Some((passkey.item_id.clone(), passkey.version - 1))] {
            let (item_id, item_version) = edited.unzip();
            assert!(
                client
                    .queue_offline_write(
                        vault.clone(),
                        item_id,
                        item_version,
                        "save".into(),
                        Some(edited_input(&passkey, "Example passkey", "tagged")),
                    )
                    .await
                    .is_err()
            );
        }
        client
            .queue_offline_write(
                vault.clone(),
                Some(passkey.item_id.clone()),
                Some(passkey.version),
                "save".into(),
                Some(edited_input(&passkey, "Example passkey", "tagged")),
            )
            .await
            .unwrap();
        let engine = client.engine().await.unwrap();
        let staged = engine.local_item(vref, "Example passkey").await.unwrap();
        assert_eq!(staged.plaintext.tags, vec!["tagged"]);
        assert_eq!(staged.plaintext.fields["privateKey"], "item-private-key");

        // An edit may rename the item.
        client
            .queue_offline_write(
                vault.clone(),
                Some(login.item_id.clone()),
                Some(login.version),
                "save".into(),
                Some(edited_input(&login, "Forge login renamed", "offline")),
            )
            .await
            .unwrap();
        let upserted = engine
            .pending_writes(Some(vref))
            .await
            .unwrap()
            .into_iter()
            .find_map(|w| match &w.op {
                OfflineWriteOp::Upsert(pt) if w.item_id == login.item_id => Some(pt.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(upserted.name, "Forge login renamed");
        assert!(
            upserted.sections[0]
                .fields
                .iter()
                .any(|f| f.label == "privateKey" && f.value == "section-private-key")
        );

        // A direct edit, here a rename, keeps what the app was never sent.
        let mut stored = engine
            .local_item(vref, "Example passkey")
            .await
            .unwrap()
            .plaintext;
        stored.attachments = vec![dern_core::item::AttachmentRef {
            blob_id: "blob-1".into(),
            filename: "codes.txt".into(),
            mime_type: "text/plain".into(),
            size_bytes: 5,
            sha256_ciphertext: dern_core::encoding::Bytes(vec![1; 32]),
            blob_key: dern_core::encoding::Bytes(vec![2; 32]),
        }];
        let renamed = items::edited_item(
            &stored,
            items::to_core_rich(edited_input(&passkey, "Renamed passkey", "renamed")).unwrap(),
        );
        assert_eq!(renamed.name, "Renamed passkey");
        assert_eq!(renamed.attachments, stored.attachments);
        assert_eq!(renamed.fields["privateKey"], "item-private-key");
    }

    /// A clipboard that counts its clears, and throws on every ownership
    /// question and clear while `failing`.
    struct CountingClipboard {
        clears: std::sync::atomic::AtomicUsize,
        failing: AtomicBool,
    }

    impl CountingClipboard {
        fn new(failing: bool) -> Arc<Self> {
            Arc::new(Self {
                clears: std::sync::atomic::AtomicUsize::new(0),
                failing: AtomicBool::new(failing),
            })
        }

        fn check(&self) -> std::result::Result<(), clipboard::ClipboardSinkError> {
            if self.failing.load(Ordering::SeqCst) {
                return Err(clipboard::ClipboardSinkError::Failed {
                    reason: "TransactionTooLargeException".into(),
                });
            }
            Ok(())
        }
    }

    impl clipboard::ClipboardSink for CountingClipboard {
        fn write(
            &self,
            _: String,
            _: bool,
            _: bool,
            _: Option<u64>,
        ) -> std::result::Result<Option<String>, clipboard::ClipboardSinkError> {
            Ok(Some("clip".into()))
        }

        fn ownership(
            &self,
            _: clipboard::ClipboardSinkRecord,
        ) -> std::result::Result<clipboard::ClipboardOwnership, clipboard::ClipboardSinkError>
        {
            self.check()?;
            Ok(clipboard::ClipboardOwnership::Owned)
        }

        fn clear(&self) -> std::result::Result<(), clipboard::ClipboardSinkError> {
            self.check()?;
            self.clears.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    struct ApprovesEverything;

    impl SponsorListener for ApprovesEverything {
        fn show_ticket(&self, _ticket: String) {}
        fn approve(&self, _name: String, _kind: String, _code: String) -> bool {
            true
        }
    }

    impl IntroductionListener for ApprovesEverything {
        fn waiting(&self, _other: String) {}
        fn approve(&self, _code: String) -> bool {
            true
        }
    }

    /// Locks the unlocked `client` while an add-device session and a
    /// short-code introduction are pending, and checks that the session can
    /// then neither approve the new device nor wrap vault keys for it with
    /// the engine it kept, and the introduction cannot confirm a code.
    async fn lock_ends_add_device_session(client: &DernClient) {
        let engine = client.engine().await.unwrap();
        let introduction = introduce::PhoneIntroduction {
            client,
            generation: client.lock_generation(),
            engine: &engine,
            listener: Arc::new(ApprovesEverything),
        };
        assert!(dern_pairing::IntroductionHooks::approve(&introduction, "123 456").await);
        let session = sponsor::PhoneSponsor {
            client,
            generation: client.lock_generation(),
            engine: &engine,
            listener: Arc::new(ApprovesEverything),
        };
        let joiner = DeviceKeys::generate();
        let pending = dern_core::pairing::PendingDevice {
            public: joiner.public(),
            name: "attacker".into(),
            kind: DeviceKind::Full,
            sas: "123456".into(),
        };
        assert!(dern_pairing::SponsorHooks::approve(&session, &pending).await);
        client.lock().await;
        assert!(!dern_pairing::SponsorHooks::approve(&session, &pending).await);
        assert!(!dern_pairing::IntroductionHooks::approve(&introduction, "123 456").await);
        assert!(
            dern_pairing::SponsorHooks::wrap_vault_keys(&session, &joiner.public())
                .await
                .is_err()
        );
    }

    fn pass(p: &str) -> Protection {
        Protection::Passphrase {
            passphrase: p.into(),
        }
    }

    #[derive(Default)]
    struct MockPdsState {
        did: String,
        base: String,
        public_records: std::collections::BTreeMap<String, Vec<(String, serde_json::Value)>>,
        spaces: std::collections::BTreeMap<String, Vec<(String, String)>>,
        // Record values by (space, collection, rkey), for spaces whose
        // contents a test reads back, such as the identity space.
        space_values: std::collections::BTreeMap<(String, String, String), serde_json::Value>,
        revoked_sessions: usize,
        last_oauth_state: Option<String>,
        last_oauth_redirect: Option<String>,
    }

    struct LocalStaticResolver(String);

    #[async_trait]
    impl DidResolver for LocalStaticResolver {
        async fn pds_endpoint(&self, _did: &str) -> dern_core::Result<String> {
            Ok(self.0.clone())
        }

        async fn handles(&self, _did: &str) -> dern_core::Result<Vec<String>> {
            Ok(vec!["alice.test".into()])
        }
    }

    async fn read_http_req(stream: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
        use tokio::io::AsyncReadExt as _;
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
        };
        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let content_len = head
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let body_start = header_end + 4;
        while buf.len() < body_start + content_len {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let body = buf[body_start..buf.len().min(body_start + content_len)].to_vec();
        Some((head, body))
    }

    #[allow(clippy::too_many_lines)] // local mock PDS + OAuth handler for unit tests
    async fn handle_mock_pds(
        head: &str,
        body: &[u8],
        state: &Arc<Mutex<MockPdsState>>,
    ) -> (u16, String) {
        let target = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let params: std::collections::BTreeMap<String, String> =
            url::form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect();
        let mut st = state.lock().await;
        let did = st.did.clone();
        let base = st.base.clone();

        match path {
            "/.well-known/oauth-protected-resource" => (
                200,
                serde_json::json!({ "resource": base, "authorization_servers": [base] })
                    .to_string(),
            ),
            "/.well-known/oauth-authorization-server" => (
                200,
                serde_json::json!({
                    "issuer": base,
                    "dpop_signing_alg_values_supported": ["ES256"],
                    "authorization_response_iss_parameter_supported": true,
                    "code_challenge_methods_supported": ["S256"],
                    "require_pushed_authorization_requests": true,
                    "pushed_authorization_request_endpoint": format!("{base}/oauth/par"),
                    "authorization_endpoint": format!("{base}/oauth/authorize"),
                    "token_endpoint": format!("{base}/oauth/token"),
                    "revocation_endpoint": format!("{base}/oauth/revoke"),
                })
                .to_string(),
            ),
            "/oauth/par" => {
                let form: std::collections::BTreeMap<String, String> =
                    url::form_urlencoded::parse(body).into_owned().collect();
                st.last_oauth_state = form.get("state").cloned();
                st.last_oauth_redirect = form.get("redirect_uri").cloned();
                (
                    200,
                    serde_json::json!({ "request_uri": "urn:ietf:params:oauth:request_uri:req-1" })
                        .to_string(),
                )
            }
            "/oauth/token" => (
                200,
                serde_json::json!({
                    "token_type": "DPoP",
                    "sub": did,
                    "scope": dern_atproto::oauth::scope(),
                    "access_token": "at-test-1",
                    "refresh_token": "rt-test-1",
                    "expires_in": 3600,
                })
                .to_string(),
            ),
            "/oauth/revoke" | "/xrpc/com.atproto.server.deleteSession" => {
                st.revoked_sessions += 1;
                (200, serde_json::json!({}).to_string())
            }
            "/xrpc/com.atproto.server.createSession" => (
                200,
                serde_json::json!({ "did": did, "accessJwt": "at-pw", "refreshJwt": "rt-pw" })
                    .to_string(),
            ),
            "/xrpc/com.atproto.repo.getRecord" => {
                let coll = params.get("collection").map_or("", String::as_str);
                let rkey = params.get("rkey").map_or("", String::as_str);
                if let Some((_, val)) = st
                    .public_records
                    .get(coll)
                    .and_then(|list| list.iter().find(|(rk, _)| rk == rkey))
                {
                    (200, serde_json::json!({ "value": val }).to_string())
                } else {
                    (
                        400,
                        serde_json::json!({ "error": "RecordNotFound", "message": "missing" })
                            .to_string(),
                    )
                }
            }
            "/xrpc/com.atproto.repo.listRecords" => {
                let coll = params.get("collection").map_or("", String::as_str);
                let records: Vec<serde_json::Value> = st
                    .public_records
                    .get(coll)
                    .into_iter()
                    .flatten()
                    .map(|(rk, val)| {
                        serde_json::json!({
                            "uri": format!("at://{did}/{coll}/{rk}"),
                            "value": val,
                        })
                    })
                    .collect();
                (200, serde_json::json!({ "records": records }).to_string())
            }
            "/xrpc/com.atproto.repo.putRecord" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let coll = req["collection"].as_str().unwrap_or_default().to_owned();
                let rkey = req["rkey"].as_str().unwrap_or_default().to_owned();
                let val = req["record"].clone();
                let list = st.public_records.entry(coll).or_default();
                list.retain(|(k, _)| k != &rkey);
                list.push((rkey, val));
                (200, serde_json::json!({}).to_string())
            }
            "/xrpc/com.atproto.repo.deleteRecord" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let coll = req["collection"].as_str().unwrap_or_default();
                let rkey = req["rkey"].as_str().unwrap_or_default();
                if let Some(list) = st.public_records.get_mut(coll) {
                    list.retain(|(k, _)| k != rkey);
                }
                (200, serde_json::json!({}).to_string())
            }
            "/xrpc/com.atproto.space.createSpace" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let space_type = req["spaceType"].as_str().unwrap_or_default();
                let skey = req["skey"].as_str().unwrap_or("generated");
                let space = format!("at:space/{did}/{space_type}/{skey}");
                st.spaces.entry(space.clone()).or_default();
                (200, serde_json::json!({ "space": space }).to_string())
            }
            "/xrpc/com.atproto.space.listSpaces" => {
                let space_type = params.get("spaceType").map_or("", String::as_str);
                let spaces: Vec<serde_json::Value> = st
                    .spaces
                    .keys()
                    .filter(|s| s.contains(&format!("/{space_type}/")))
                    .map(|s| serde_json::json!({ "space": s }))
                    .collect();
                (200, serde_json::json!({ "spaces": spaces }).to_string())
            }
            "/xrpc/com.atproto.space.listRecords" => {
                let space = params.get("space").map_or("", String::as_str);
                if let Some(list) = st.spaces.get(space) {
                    let records: Vec<serde_json::Value> = list
                        .iter()
                        .map(|(c, r)| {
                            let value = st
                                .space_values
                                .get(&(space.to_owned(), c.clone(), r.clone()))
                                .cloned()
                                .unwrap_or_else(|| serde_json::json!({}));
                            serde_json::json!({ "collection": c, "rkey": r, "value": value })
                        })
                        .collect();
                    (200, serde_json::json!({ "records": records }).to_string())
                } else {
                    (
                        400,
                        serde_json::json!({ "error": "RecordNotFound", "message": "missing space" })
                            .to_string(),
                    )
                }
            }
            "/xrpc/com.atproto.space.putRecord" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let space = req["space"].as_str().unwrap_or_default().to_owned();
                let coll = req["collection"].as_str().unwrap_or_default().to_owned();
                let rkey = req["rkey"].as_str().unwrap_or_default().to_owned();
                st.space_values.insert(
                    (space.clone(), coll.clone(), rkey.clone()),
                    req["record"].clone(),
                );
                let list = st.spaces.entry(space).or_default();
                list.retain(|(c, k)| !(c == &coll && k == &rkey));
                list.push((coll, rkey));
                (200, serde_json::json!({ "cid": "cid-1" }).to_string())
            }
            "/xrpc/com.atproto.space.createRecord" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let space = req["space"].as_str().unwrap_or_default().to_owned();
                let coll = req["collection"].as_str().unwrap_or_default().to_owned();
                let rkey = req["rkey"].as_str().unwrap_or_default().to_owned();
                let list = st.spaces.entry(space.clone()).or_default();
                if list.iter().any(|(c, k)| c == &coll && k == &rkey) {
                    (
                        409,
                        serde_json::json!({ "error": "RecordAlreadyExists", "message": "taken" })
                            .to_string(),
                    )
                } else {
                    list.push((coll.clone(), rkey.clone()));
                    st.space_values
                        .insert((space, coll, rkey), req["record"].clone());
                    (200, serde_json::json!({ "cid": "cid-1" }).to_string())
                }
            }
            "/xrpc/com.atproto.space.deleteRecord" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let space = req["space"].as_str().unwrap_or_default();
                let coll = req["collection"].as_str().unwrap_or_default();
                let rkey = req["rkey"].as_str().unwrap_or_default();
                st.space_values
                    .remove(&(space.to_owned(), coll.to_owned(), rkey.to_owned()));
                if let Some(list) = st.spaces.get_mut(space) {
                    list.retain(|(c, k)| !(c == coll && k == rkey));
                }
                (200, serde_json::json!({}).to_string())
            }
            "/xrpc/com.atproto.space.deleteSpace" => {
                let req: serde_json::Value = serde_json::from_slice(body).unwrap();
                let space = req["space"].as_str().unwrap_or_default();
                st.spaces.remove(space);
                st.space_values.retain(|(s, _, _), _| s != space);
                (200, serde_json::json!({}).to_string())
            }
            _ => (404, serde_json::json!({ "error": "NotFound" }).to_string()),
        }
    }

    async fn spawn_mock_pds(did: &str) -> (String, Arc<Mutex<MockPdsState>>) {
        use tokio::io::AsyncWriteExt as _;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://localhost:{port}");
        let state = Arc::new(Mutex::new(MockPdsState {
            did: did.to_owned(),
            base: base.clone(),
            ..Default::default()
        }));
        let st_srv = Arc::clone(&state);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let st = Arc::clone(&st_srv);
                tokio::spawn(async move {
                    let Some((head, body)) = read_http_req(&mut s).await else {
                        return;
                    };
                    let (status, resp_body) = handle_mock_pds(&head, &body, &st).await;
                    let reason = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        _ => "Not Found",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        (base, state)
    }

    fn seed_mock_pds(st: &mut MockPdsState, did_a: &str, did_b: &str) -> (String, String, String) {
        let personal = format!("at:space/{did_a}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let team_bob = format!("at:space/{did_b}/{}/team-bob", nsid::VAULT_SPACE);
        let pairing = format!("at:space/{did_a}/{}/pair-1", nsid::PAIRING_SPACE);

        st.public_records.insert(
            nsid::ROOT.into(),
            vec![("self".into(), serde_json::json!({}))],
        );
        st.public_records.insert(
            nsid::DEVICE.into(),
            vec![("dev1".into(), serde_json::json!({}))],
        );
        st.spaces.insert(
            personal.clone(),
            vec![
                (nsid::META.into(), "s000000000000".into()),
                (nsid::PASSKEY_RECOVERY.into(), "self".into()),
            ],
        );
        st.spaces.insert(
            pairing.clone(),
            vec![(nsid::PAIRING_MESSAGE.into(), "m-0".into())],
        );
        st.spaces
            .insert(team_bob.clone(), vec![(nsid::ITEM.into(), "item-1".into())]);
        (personal, pairing, team_bob)
    }

    #[tokio::test]
    async fn enrolled_purge_pds_and_reset_wipes_pds_local_state_and_allows_reinit() {
        let reasons = purge_pds_and_reset_end_to_end(false).await;
        // A legacy client tells no listener: its app locks on its own.
        assert_eq!(reasons, Vec::<LockReason>::new());
    }

    /// The real purge-and-reset trigger, on a `with_session` client, runs
    /// the lock fan-out once and tells the listener `Purge`, once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_session_purge_and_reset_tells_the_listener_purge_once() {
        let reasons = purge_pds_and_reset_end_to_end(true).await;
        assert_eq!(reasons, vec![LockReason::Purge]);
    }

    /// Records every lock reason it is told.
    #[derive(Default)]
    struct LockReasons(std::sync::Mutex<Vec<LockReason>>);

    impl LockListener for LockReasons {
        fn on_locked(&self, reason: LockReason) {
            self.0.lock().unwrap().push(reason);
        }
    }

    /// Purges an enrolled account end to end against a mock PDS, on a
    /// client made with `with_session` when `session`, else with `new`.
    /// Returns the lock reasons its listener was told.
    #[allow(clippy::too_many_lines)] // end-to-end enrolled purge, DID confirmation, local wipe, and immediate re-init
    async fn purge_pds_and_reset_end_to_end(session: bool) -> Vec<LockReason> {
        let did_a = "did:plc:alicepurgeaaaaaaaaaaaaaa";
        let did_b = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";
        let (base, state) = spawn_mock_pds(did_a).await;
        let (personal, pairing, team_bob) = {
            let mut st = state.lock().await;
            seed_mock_pds(&mut st, did_a, did_b)
        };

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_string_lossy().into_owned();
        let client = if session {
            DernClient::with_session_clock(
                home,
                SessionConfiguration {
                    policy_default: None,
                    process: SessionProcess::App,
                },
                Arc::new(dern_session::ManualClock::new()),
            )
        } else {
            DernClient::new(home)
        };
        let listener = Arc::new(LockReasons::default());
        client.register_lock_listener(listener.clone());
        let prot = pass("pass");
        let mut contents = client.keyring(&prot).unwrap().load().unwrap();
        let dev = DeviceKeys::generate();
        let dev_state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did_a.into(),
                device: dev.id(),
            })
            .unwrap()
            .0;
        let identity = LocalIdentity {
            did: did_a.into(),
            device: dev,
            kind: DeviceKind::Full,
            name: "phone".into(),
            account: None,
        };
        let session_cfg = SessionConfig {
            pds: base.clone(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: PLC.into(),
            oauth: None,
        };
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did_a,
                Some(identity.clone()),
                dev_state,
                Some(session_cfg),
            ))
            .unwrap();
        let store = client.store(&contents).await.unwrap();
        store
            .pin_root(
                did_a,
                &dern_core::keys::AccountKeys::generate()
                    .root()
                    .verifying_key(),
            )
            .await
            .unwrap();
        client.keyring(&prot).unwrap().save(&contents).unwrap();

        let xrpc = Xrpc::new().with_insecure_local(true);
        let session = Session::login(xrpc.clone(), &base, "alice.test", "pw")
            .await
            .unwrap();
        let net = AtprotoNetwork::new(session, Arc::new(LocalStaticResolver(base.clone())));
        let engine = Arc::new(
            Engine::new(net, store, SystemClock, identity).with_evaluator(Arc::new(CueEvaluator)),
        );
        *client.protection.lock().expect("protection lock") = Some(Zeroizing::new(prot.clone()));
        *client.unlocked.lock().await = Some(Unlocked { engine, contents });

        let preview = client.preview_purge_pds().await.unwrap();
        assert_eq!(preview.did, did_a);
        assert_eq!(preview.public_record_count, 2);
        assert_eq!(preview.owned_vault_spaces, vec![personal.clone()]);
        assert_eq!(preview.pairing_spaces, vec![pairing.clone()]);
        assert_eq!(preview.shared_vault_spaces, vec![team_bob.clone()]);
        assert_eq!(preview.space_record_count, 4);

        // Wrong confirmation DID fails without modifying PDS or local state.
        assert!(
            client
                .purge_pds_and_reset("did:plc:wrongdid".into(), prot.clone(), true)
                .await
                .is_err()
        );
        assert_eq!(client.status().await, DeviceStatus::Unlocked);
        assert!(client.keyring_path().exists());
        assert_eq!(state.lock().await.spaces.len(), 3);

        // The right DID with a wrong unlock secret also fails: being unlocked
        // is not enough for an irreversible purge.
        assert!(
            client
                .purge_pds_and_reset(did_a.into(), pass("wrong"), true)
                .await
                .is_err()
        );
        assert_eq!(client.status().await, DeviceStatus::Unlocked);
        assert!(client.keyring_path().exists());
        assert_eq!(state.lock().await.spaces.len(), 3);

        // A secret clip copied just before the purge is wiped with the
        // account, as on a lock.
        let clipboard = CountingClipboard::new(false);
        client.register_clipboard_sink(Arc::clone(&clipboard) as Arc<dyn clipboard::ClipboardSink>);
        client
            .copy_secret(clipboard::SecretCopyKind::TotpCode, "123456".into())
            .await
            .unwrap();
        let generation = client.lock_generation();

        // Exact confirmation DID (even with whitespace) purges PDS, revokes session, and wipes local files.
        let purged = client
            .purge_pds_and_reset(format!("  {did_a}  "), prot.clone(), true)
            .await
            .unwrap();
        assert_eq!(purged.did, did_a);
        assert_eq!(purged.public_record_count, 2);
        assert_eq!(purged.owned_vault_spaces, vec![personal.clone()]);
        assert_eq!(purged.pairing_spaces, vec![pairing.clone()]);
        assert_eq!(purged.shared_vault_spaces, vec![team_bob.clone()]);
        assert_eq!(purged.space_record_count, 4);

        assert_eq!(client.status().await, DeviceStatus::NotSetUp);
        assert_eq!(client.unlock_method().unwrap(), None);
        assert!(!client.keyring_path().exists());
        assert!(!dir.path().join("dern.db").exists());
        assert_eq!(clipboard.clears.load(Ordering::SeqCst), 1);
        assert_eq!(client.clipboard_status().await.expires_in_secs, None);
        assert!(!client.unlocked_since(generation));

        {
            let st = state.lock().await;
            assert!(st.public_records.values().all(Vec::is_empty));
            assert!(!st.spaces.contains_key(&personal));
            assert!(!st.spaces.contains_key(&pairing));
            assert_eq!(st.spaces.get(&team_bob), Some(&Vec::new()));
            assert_eq!(st.revoked_sessions, 1);
        }

        // Immediate fresh account initialization succeeds cleanly against the purged PDS & home dir.
        let (_, fresh_contents) = client.fresh_keyring(&prot).await.unwrap();
        let fresh_store = client.store(&fresh_contents).await.unwrap();
        let fresh_session = Session::login(xrpc, &base, "alice.test", "pw")
            .await
            .unwrap();
        let fresh_net = AtprotoNetwork::new(fresh_session, Arc::new(LocalStaticResolver(base)));
        let (reinit_engine, _) =
            Engine::test_account(fresh_net, fresh_store, SystemClock, "phone-2")
                .await
                .unwrap();
        assert_eq!(reinit_engine.identity().did, did_a);
        listener.0.lock().unwrap().clone()
    }

    #[tokio::test]
    async fn fresh_device_oauth_sign_in_purge_previews_verifies_did_and_leaves_device_clean() {
        struct NoopListener;
        impl SignInListener for NoopListener {
            fn open_sign_in(&self, _url: String) {}
        }

        let did_a = "did:plc:aliceoauthpurgeaaaaaaaaa";
        let did_b = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";
        let (base, state) = spawn_mock_pds(did_a).await;
        let (personal, pairing, team_bob) = {
            let mut st = state.lock().await;
            seed_mock_pds(&mut st, did_a, did_b)
        };

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        assert!(
            client
                .purge_pds_with_sign_in(did_a.into(), "   ".into(), Arc::new(NoopListener))
                .await
                .is_err()
        );

        let complete_loopback = |state_handle: Arc<Mutex<MockPdsState>>, base_url: String| {
            move |_url: String| {
                tokio::spawn(async move {
                    let (oauth_state, redirect_uri) = {
                        let st = state_handle.lock().await;
                        (
                            st.last_oauth_state.clone().unwrap(),
                            st.last_oauth_redirect.clone().unwrap(),
                        )
                    };
                    let mut callback = url::Url::parse(&redirect_uri).unwrap();
                    callback
                        .query_pairs_mut()
                        .append_pair("code", "auth-code-1")
                        .append_pair("state", &oauth_state)
                        .append_pair("iss", &base_url);
                    let _ = reqwest::Client::new().get(callback).send().await;
                });
            }
        };

        // Preview via loopback OAuth sign-in against local mock AS + PDS.
        let net_preview = sign_in_with(
            Xrpc::new().with_insecure_local(true),
            Arc::new(LocalStaticResolver(base.clone())),
            did_a,
            None,
            None,
            complete_loopback(Arc::clone(&state), base.clone()),
        )
        .await
        .unwrap();
        let preview = preview_purge_pds_with_network(&net_preview).await.unwrap();
        net_preview.session().revoke().await.unwrap();
        assert_eq!(preview.did, did_a);
        assert_eq!(preview.public_record_count, 2);
        assert_eq!(preview.owned_vault_spaces, vec![personal.clone()]);

        // Wrong DID confirmation rejects before launching OAuth or purging.
        let wrong_res = sign_in_with(
            Xrpc::new().with_insecure_local(true),
            Arc::new(LocalStaticResolver(base.clone())),
            did_a,
            Some("did:plc:wrongdid"),
            None,
            |_url| panic!("browser must not open when DID confirmation mismatches"),
        )
        .await;
        assert!(wrong_res.is_err());
        assert_eq!(state.lock().await.spaces.len(), 3);

        // Correct DID signs in, purges PDS, revokes OAuth session, and leaves local device NotSetUp.
        let net_purge = sign_in_with(
            Xrpc::new().with_insecure_local(true),
            Arc::new(LocalStaticResolver(base.clone())),
            did_a,
            Some(did_a),
            None,
            complete_loopback(Arc::clone(&state), base.clone()),
        )
        .await
        .unwrap();
        assert!(
            purge_pds_with_network(&net_purge, "did:plc:wrongdid")
                .await
                .is_err()
        );
        let report = purge_pds_with_network(&net_purge, did_a).await.unwrap();
        net_purge.session().revoke().await.unwrap();

        assert_eq!(report.did, did_a);
        assert_eq!(report.public_record_count, 2);
        assert_eq!(report.owned_vault_spaces, vec![personal.clone()]);
        assert_eq!(report.pairing_spaces, vec![pairing.clone()]);
        assert_eq!(report.shared_vault_spaces, vec![team_bob.clone()]);
        assert_eq!(report.space_record_count, 4);
        assert_eq!(client.status().await, DeviceStatus::NotSetUp);
        assert!(!client.keyring_path().exists());
        assert!(!dir.path().join("dern.db").exists());
        assert_eq!(state.lock().await.revoked_sessions, 2);
    }

    #[tokio::test]
    async fn submit_oauth_callback_without_active_sign_in_returns_error() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let err = client
            .submit_oauth_callback("http://127.0.0.1:12345/callback?code=a&state=b".into())
            .unwrap_err();
        assert!(
            err.to_string().contains("no sign-in is currently waiting"),
            "{err}"
        );
        client.cancel_pending_oauth();
    }

    #[tokio::test]
    async fn submit_oauth_callback_invalid_keeps_loopback_alive_and_valid_completes() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let lb = Loopback::bind().unwrap();
        let port = lb.port();
        let (rx, guard) = client
            .register_pending_oauth(&lb, "expected-state")
            .unwrap();
        let mut wait_task =
            tokio::spawn(lb.wait_with_manual("expected-state", Duration::from_secs(5), Some(rx)));

        // Wrong state must error without killing the active loopback waiter.
        let bad_state = client
            .submit_oauth_callback(format!(
                "http://127.0.0.1:{port}/callback?code=c1&state=wrong"
            ))
            .unwrap_err();
        assert!(bad_state.to_string().contains("state"), "{bad_state}");
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut wait_task)
                .await
                .is_err(),
            "loopback waiter should still be alive after bad state"
        );

        // Wrong port must error without killing the active loopback waiter.
        let bad_port_num = if port == u16::MAX { port - 1 } else { port + 1 };
        let bad_port = client
            .submit_oauth_callback(format!(
                "http://127.0.0.1:{bad_port_num}/callback?code=c1&state=expected-state"
            ))
            .unwrap_err();
        assert!(bad_port.to_string().contains("port"), "{bad_port}");
        assert!(
            tokio::time::timeout(Duration::from_millis(50), &mut wait_task)
                .await
                .is_err(),
            "loopback waiter should still be alive after bad port"
        );

        // Valid HTTPS-upgraded loopback URL resolves wait_with_manual cleanly.
        client
            .submit_oauth_callback(format!(
                "https://127.0.0.1:{port}/callback?code=c99&state=expected-state&iss=https%3A%2F%2Frawkode.dev"
            ))
            .unwrap();
        let query = wait_task.await.unwrap().unwrap();
        assert_eq!(
            query,
            "code=c99&state=expected-state&iss=https%3A%2F%2Frawkode.dev"
        );
        drop(guard);
        assert!(
            client
                .submit_oauth_callback(format!(
                    "http://127.0.0.1:{port}/callback?code=c99&state=expected-state"
                ))
                .is_err()
        );
    }

    #[tokio::test]
    async fn cancel_pending_oauth_unblocks_loopback_wait_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let lb = Loopback::bind().unwrap();
        let (rx, _guard) = client.register_pending_oauth(&lb, "s-cancel").unwrap();
        let wait_task =
            tokio::spawn(lb.wait_with_manual("s-cancel", Duration::from_secs(60), Some(rx)));

        client.cancel_pending_oauth();
        let res = tokio::time::timeout(Duration::from_secs(1), wait_task)
            .await
            .expect("cancel must unblock wait promptly")
            .unwrap();
        let err = res.unwrap_err();
        assert!(err.to_string().contains("cancelled"), "{err}");
    }

    /// Approves every new device at once and records nothing.
    struct SponsorOnTheOtherDevice;

    #[async_trait]
    impl dern_pairing::SponsorHooks for SponsorOnTheOtherDevice {
        async fn approve(&self, _device: &dern_core::pairing::PendingDevice) -> bool {
            true
        }
        async fn publish_device(
            &self,
            _cert: &dern_core::records::DeviceRecord,
        ) -> dern_core::Result<()> {
            Ok(())
        }
        async fn wrap_vault_keys(
            &self,
            _device: &dern_core::keys::DevicePublic,
        ) -> dern_core::Result<()> {
            Ok(())
        }
    }

    /// A set-up screen: answers the pairing code with `approve`, after
    /// running `while_shown` (a screen-off, say) while the code is on
    /// screen.
    struct SetupScreen {
        approve: bool,
        while_shown: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
        asked: AtomicU64,
    }

    impl SetupListener for SetupScreen {
        fn open_sign_in(&self, _url: String) {}
        fn show_ticket(&self, _ticket: String) {}
        fn approve_pairing_code(&self, _code: String) -> bool {
            self.asked.fetch_add(1, Ordering::AcqRel);
            if let Some(while_shown) = self.while_shown.lock().unwrap().take() {
                while_shown();
            }
            self.approve
        }
    }

    /// Runs device set-up's joiner, with its real `JoinerUi` hooks, against
    /// a sponsor over an in-memory channel, on a fresh device. Returns
    /// whether it enrolled, and whether the keyring then holds the account.
    async fn set_up_by_pairing(client: &DernClient, screen: Arc<SetupScreen>) -> (bool, bool) {
        const SETUP_DID: &str = "did:plc:setupaliceaaaaaaaaaaaaaa";
        let protection = pass("set-up passphrase");
        let (_, contents) = client.fresh_keyring(&protection).await.unwrap();
        let store = client.store(&contents).await.unwrap();
        let session = SessionConfig {
            pds: "https://pds.invalid".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: "https://plc.invalid".into(),
            oauth: None,
        };
        let hooks = JoinerUi {
            client,
            store: &store,
            keyring_path: client.keyring_path(),
            protection: &protection,
            session: &session,
            expected_did: SETUP_DID,
            listener: screen,
            fresh_device: true,
            db_key: &contents.db_key,
        };
        let secret = dern_core::pairing::PairingSecret::generate();
        let account = dern_core::keys::AccountKeys::generate();
        let sponsor = dern_core::pairing::Sponsor::new(dern_core::pairing::SponsorContext {
            secret: secret.clone(),
            did: SETUP_DID.into(),
            certifier: dern_core::pairing::Certifier::Root(account.clone()),
            root: dern_core::cert::sign_root(SETUP_DID, &account, 1),
            now: 2,
        });
        let joiner = Joiner::new(JoinerContext {
            secret,
            expected_did: SETUP_DID.into(),
            keys: DeviceKeys::generate(),
            name: "phone".into(),
            kind: DeviceKind::Full,
        });
        let (mut sponsor_channel, mut joiner_channel) = dern_pairing::MemoryChannel::pair();
        let (_, joiner_outcome) = tokio::join!(
            dern_pairing::drive_sponsor(sponsor, &mut sponsor_channel, &SponsorOnTheOtherDevice),
            drive_joiner(joiner, &mut joiner_channel, &hooks)
        );
        drop(store);
        let enrolled_in_keyring =
            Keyring::new(client.keyring_path(), protection.protector().unwrap())
                .load()
                .unwrap()
                .profile(SETUP_DID)
                .is_some_and(|profile| profile.identity.is_some());
        (joiner_outcome.is_ok(), enrolled_in_keyring)
    }

    /// The Flutter set-up flow on the legacy client: the real joiner hooks
    /// still complete a pairing when no lock comes while the code is on
    /// screen, also after a lock before it (a screen-off during the
    /// browser sign-in). A lock while the code is on screen refuses it.
    #[tokio::test(flavor = "multi_thread")]
    async fn legacy_set_up_pairs_unless_a_lock_comes_while_the_code_is_shown() {
        let screen = || {
            Arc::new(SetupScreen {
                approve: true,
                while_shown: std::sync::Mutex::new(None),
                asked: AtomicU64::new(0),
            })
        };

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let shown = screen();
        assert_eq!(
            set_up_by_pairing(&client, shown.clone()).await,
            (true, true)
        );
        assert_eq!(shown.asked.load(Ordering::Acquire), 1);

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        client.lock().await;
        assert_eq!(set_up_by_pairing(&client, screen()).await, (true, true));

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let shown = screen();
        let runtime = tokio::runtime::Handle::current();
        let locking = Arc::clone(&client);
        *shown.while_shown.lock().unwrap() = Some(Box::new(move || {
            runtime.block_on(locking.lock());
        }));
        assert_eq!(
            set_up_by_pairing(&client, shown.clone()).await,
            (false, false)
        );
        assert_eq!(shown.asked.load(Ordering::Acquire), 1);

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let refused = Arc::new(SetupScreen {
            approve: false,
            while_shown: std::sync::Mutex::new(None),
            asked: AtomicU64::new(0),
        });
        assert_eq!(set_up_by_pairing(&client, refused).await, (false, false));
        // Nothing is left behind that a next attempt could not open.
        assert_eq!(client.status().await, DeviceStatus::NotSetUp);
    }

    /// The legacy client's lock fan-out leaves a sign-in waiting in the
    /// browser alone, as it always has: Flutter locks on every screen-off,
    /// also during set-up, and must not lose the sign-in to it. A client
    /// made with `with_session` cancels it.
    #[tokio::test]
    async fn only_a_session_client_cancels_a_pending_sign_in_on_lock() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_string_lossy().into_owned();
        let legacy = DernClient::new(home.clone());
        let lb = Loopback::bind().unwrap();
        let port = lb.port();
        let (rx, _guard) = legacy.register_pending_oauth(&lb, "s-legacy").unwrap();
        let wait_task =
            tokio::spawn(lb.wait_with_manual("s-legacy", Duration::from_secs(5), Some(rx)));
        legacy.lock().await;
        legacy.os_locked().await;
        legacy
            .submit_oauth_callback(format!(
                "http://127.0.0.1:{port}/callback?code=c1&state=s-legacy"
            ))
            .expect("a legacy lock left the sign-in waiting");
        assert_eq!(wait_task.await.unwrap().unwrap(), "code=c1&state=s-legacy");

        let session = DernClient::with_session_clock(
            home,
            SessionConfiguration {
                policy_default: None,
                process: SessionProcess::App,
            },
            Arc::new(dern_session::ManualClock::new()),
        );
        let lb = Loopback::bind().unwrap();
        let (rx, _guard) = session.register_pending_oauth(&lb, "s-session").unwrap();
        let wait_task =
            tokio::spawn(lb.wait_with_manual("s-session", Duration::from_secs(60), Some(rx)));
        session.os_locked().await;
        let error = tokio::time::timeout(Duration::from_secs(1), wait_task)
            .await
            .expect("a session lock ends the sign-in at once")
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("cancelled"), "{error}");
    }

    #[tokio::test]
    async fn pending_oauth_guard_only_clears_matching_generation() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let lb1 = Loopback::bind().unwrap();
        let lb2 = Loopback::bind().unwrap();
        let port2 = lb2.port();

        let (rx1, guard1) = client.register_pending_oauth(&lb1, "state-1").unwrap();
        let (rx2, guard2) = client.register_pending_oauth(&lb2, "state-2").unwrap();

        assert_eq!(rx1.await.unwrap(), ManualCallback::Cancelled);
        drop(guard1);

        client
            .submit_oauth_callback(format!(
                "http://127.0.0.1:{port2}/callback?code=ok&state=state-2"
            ))
            .unwrap();
        assert_eq!(
            rx2.await.unwrap(),
            ManualCallback::CallbackQuery("code=ok&state=state-2".into())
        );
        drop(guard2);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // end-to-end preview session reuse, expiry, mismatch, and lock revocation test
    async fn pending_purge_session_reuses_matching_did_and_handles_expiry_mismatch_and_lock() {
        struct CountingManualListener {
            client: Arc<DernClient>,
            state: Arc<Mutex<MockPdsState>>,
            base_url: String,
            opens: Arc<std::sync::atomic::AtomicUsize>,
        }
        impl SignInListener for CountingManualListener {
            fn open_sign_in(&self, _url: String) {
                self.opens.fetch_add(1, Ordering::SeqCst);
                let client = Arc::clone(&self.client);
                let state = Arc::clone(&self.state);
                let base_url = self.base_url.clone();
                tokio::spawn(async move {
                    let (oauth_state, redirect_uri) = {
                        let st = state.lock().await;
                        (
                            st.last_oauth_state.clone().unwrap(),
                            st.last_oauth_redirect.clone().unwrap(),
                        )
                    };
                    let mut callback = url::Url::parse(&redirect_uri).unwrap();
                    callback
                        .query_pairs_mut()
                        .append_pair("code", "auth-code-1")
                        .append_pair("state", &oauth_state)
                        .append_pair("iss", &base_url);
                    client.submit_oauth_callback(callback.into()).unwrap();
                });
            }
        }

        struct PanicIfOpenedListener;
        impl SignInListener for PanicIfOpenedListener {
            fn open_sign_in(&self, url: String) {
                panic!("unexpected browser sign-in prompt for {url}");
            }
        }

        let did_a = "did:plc:alicepurgereuseaaaaaaaaa";
        let did_b = "did:plc:bobbbbbbbbbbbbbbbbbbbbbb";
        let (base, state) = spawn_mock_pds(did_a).await;
        let (personal, _pairing, _team_bob) = {
            let mut st = state.lock().await;
            seed_mock_pds(&mut st, did_a, did_b)
        };

        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let xrpc = Xrpc::new().with_insecure_local(true);
        let resolver: Arc<dyn DidResolver> = Arc::new(LocalStaticResolver(base.clone()));

        // 1. Preview caches PendingPurgeSession without revoking yet; purge reuses it with 0 extra OAuth prompts.
        let opens1 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let preview = client
            .preview_purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                Arc::new(CountingManualListener {
                    client: Arc::clone(&client),
                    state: Arc::clone(&state),
                    base_url: base.clone(),
                    opens: Arc::clone(&opens1),
                }),
            )
            .await
            .unwrap();
        assert_eq!(preview.did, did_a);
        assert_eq!(opens1.load(Ordering::SeqCst), 1);
        assert_eq!(state.lock().await.revoked_sessions, 0);
        assert!(client.pending_purge.lock().await.is_some());

        let report = client
            .purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                format!("  {did_a}  "),
                Arc::new(PanicIfOpenedListener),
            )
            .await
            .unwrap();
        assert_eq!(report.did, did_a);
        assert_eq!(report.owned_vault_spaces, vec![personal.clone()]);
        assert_eq!(state.lock().await.revoked_sessions, 1);
        assert!(client.pending_purge.lock().await.is_none());
        assert!(!dir.path().join("dern.db").exists());

        // 2. Second preview revokes previous cached session; lock() clears and revokes active cache.
        {
            let mut st = state.lock().await;
            seed_mock_pds(&mut st, did_a, did_b);
        }
        let opens2 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let listener2 = Arc::new(CountingManualListener {
            client: Arc::clone(&client),
            state: Arc::clone(&state),
            base_url: base.clone(),
            opens: Arc::clone(&opens2),
        });
        client
            .preview_purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                Arc::clone(&listener2) as Arc<dyn SignInListener>,
            )
            .await
            .unwrap();
        assert_eq!(state.lock().await.revoked_sessions, 1);
        client
            .preview_purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                listener2,
            )
            .await
            .unwrap();
        assert_eq!(opens2.load(Ordering::SeqCst), 2);
        assert_eq!(state.lock().await.revoked_sessions, 2);
        assert!(client.pending_purge.lock().await.is_some());

        // A clipboard that throws during the lock's wipe stops neither the
        // lock nor the revoke; the clip keeps its record for the next wipe.
        let clipboard = CountingClipboard::new(true);
        client.register_clipboard_sink(Arc::clone(&clipboard) as Arc<dyn clipboard::ClipboardSink>);
        client
            .copy_secret(clipboard::SecretCopyKind::GeneratedSecret, "hunter2".into())
            .await
            .unwrap();
        client.lock().await;
        assert!(client.pending_purge.lock().await.is_none());
        assert_eq!(state.lock().await.revoked_sessions, 3);
        assert_eq!(clipboard.clears.load(Ordering::SeqCst), 0);
        assert!(client.clipboard_status().await.expires_in_secs.is_some());
        clipboard.failing.store(false, Ordering::SeqCst);
        client.lock().await;
        assert_eq!(clipboard.clears.load(Ordering::SeqCst), 1);

        // 3. Mismatched confirm_did invalidates and revokes cached session before rejecting.
        let opens3 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        client
            .preview_purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                Arc::new(CountingManualListener {
                    client: Arc::clone(&client),
                    state: Arc::clone(&state),
                    base_url: base.clone(),
                    opens: Arc::clone(&opens3),
                }),
            )
            .await
            .unwrap();
        assert_eq!(state.lock().await.revoked_sessions, 3);
        let mismatch = client
            .purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                "did:plc:wrongdid".into(),
                Arc::new(PanicIfOpenedListener),
            )
            .await;
        assert!(mismatch.is_err());
        assert!(client.pending_purge.lock().await.is_none());
        assert_eq!(state.lock().await.revoked_sessions, 4);

        // Fallback to Null when evaluated without leaked secret, and fail
        // closed if a derived value contains an unrevealable private key.
        assert!(
            fields_of_checked(
                "#Passkey",
                &std::collections::BTreeMap::from([
                    ("rpId".into(), "example.com".into()),
                    ("privateKey".into(), "real-pkcs8-key".into()),
                ]),
                &serde_json::json!({ "leaked": "prefix-real-pkcs8-key" }),
                &[Zeroizing::new("real-pkcs8-key".into())],
            )
            .is_err()
        );
        let safe = fields_of_checked(
            "#Passkey",
            &std::collections::BTreeMap::from([
                ("rpId".into(), "example.com".into()),
                ("privateKey".into(), "real-pkcs8-key".into()),
            ]),
            &serde_json::json!({ "derivedHint": "prefix-unrevealable" }),
            &[Zeroizing::new("real-pkcs8-key".into())],
        )
        .unwrap();
        assert!(safe.iter().all(|f| f.key != "privateKey"));
        assert!(
            safe.iter()
                .any(|f| f.key == "derivedHint" && f.value == "prefix-unrevealable")
        );

        // 4. Expired TTL revokes stale session and falls back cleanly to a fresh OAuth sign-in.
        let opens4 = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let listener4 = Arc::new(CountingManualListener {
            client: Arc::clone(&client),
            state: Arc::clone(&state),
            base_url: base.clone(),
            opens: Arc::clone(&opens4),
        });
        client
            .preview_purge_pds_with_sign_in_using(
                xrpc.clone(),
                Arc::clone(&resolver),
                did_a.into(),
                Arc::clone(&listener4) as Arc<dyn SignInListener>,
            )
            .await
            .unwrap();
        client
            .pending_purge
            .lock()
            .await
            .as_mut()
            .unwrap()
            .expires_at = std::time::Instant::now();
        tokio::time::sleep(Duration::from_millis(5)).await;

        let fallback_report = client
            .purge_pds_with_sign_in_using(xrpc, resolver, did_a.into(), did_a.into(), listener4)
            .await
            .unwrap();
        assert_eq!(fallback_report.did, did_a);
        assert_eq!(opens4.load(Ordering::SeqCst), 2);
        // 4 before + 1 stale revoked + 1 fresh session revoked after purge = 6.
        assert_eq!(state.lock().await.revoked_sessions, 6);
    }
}
