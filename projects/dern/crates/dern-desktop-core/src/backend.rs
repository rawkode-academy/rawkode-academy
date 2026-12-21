//! Pure-Rust desktop application backend wrapping `dern-core`, `dern-store`,
//! `dern-cue`, `dern-atproto`, `dern-pairing`, and `dern-agent`.
//!
//! All cryptographic operations, vault keys, device private keys, Master
//! Passwords, and `DERN-A1` Secret Keys remain strictly inside this module and
//! never cross IPC to the `WebView` JS layer.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use dern_agent::protectors::{
    Fido2HmacSecretProtector, Fido2TokenCliDriver, LinuxKeyringBackend,
    LinuxSecretServiceProtector, MacOsKeychainProtector, WindowsDpapiProtector,
};
use dern_agent::{
    AgentKeyringStore, AnyAgentProtector, ClipboardBackend, ClockSource, DefaultOsLockWatcher,
    LockReason, LockTrigger, OsLockWatcher, SystemClipboardBackend, socket_path_for_home,
};
use dern_atproto::oauth::{
    self, GrantSink, Loopback, ManualCallback, OAuthGrant, validate_manual_callback_url,
};
use dern_atproto::{
    AtprotoNetwork, DidResolver as _, PlcResolver, Session, Xrpc, is_loopback_http,
    resolve_identity,
};
use dern_core::bundle::TrustAnchor;
use dern_core::cert::{self, VerifiedAccount};
use dern_core::crypto::{VerifyingKey, random};
use dern_core::device::{DeviceEvent, DeviceState};
use dern_core::encoding::hex;
use dern_core::engine::{
    AccountIndex, Engine, ItemConflict, PERSONAL_SKEY, ResolvedItem, RichItemInput, VaultConfig,
};
use dern_core::env_policy::validate_env;
use dern_core::fsm::StateMachine as _;
use dern_core::generate::{
    ApiTokenFormat, ApiTokenOptions, GeneratorRequest, GeneratorStrength, PassphraseOptions,
    PasswordOptions, PinOptions, SshKeyOptions, WordCase, generate, measure_strength,
};
use dern_core::item::{
    AttachmentRef, CustomField, CustomFieldKind, CustomSection, ItemPlaintext, ItemType,
};
use dern_core::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use dern_core::membership::Role;
use dern_core::nsid;
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, PairingRole, PendingDevice, Sponsor, SponsorContext,
};
use dern_core::passkey;
use dern_core::ports::{
    Clock, Directory as _, GeneratorHistoryEntry, IndexedItemMeta, Network, PairingMailbox,
    SpacePolicy, SystemClock, TrustStore,
};
use dern_core::records::{Argon2Params, DeviceRecord, ItemRecord, RootRecord};
use dern_core::schema::{ConfigModule, Evaluator, ItemData};
use dern_core::totp::totp_at;
use dern_core::vault::VaultRef;
use dern_core::view::{VaultView, ViewItem};
use dern_cue::CueEvaluator;
use dern_cue::core_types;
use dern_import::{
    ApplyOptions, ApplyReport, BackupHeader, BackupOptions, ConflictReason, DotEnvMode,
    DuplicatePolicy, ExistingItemSummary, ImportBatch, ImportLimits, ImportPreview,
    KdbxCredentials, MAX_BACKUP_BYTES, WarningCode, apply_import, build_preview,
    collect_engine_batch, export_backup, import_1password_csv, import_1pux_with_limits,
    import_apple_passwords_csv, import_backup, import_bitwarden_csv, import_bitwarden_json,
    import_browser_csv, import_chrome_csv, import_cxf_batch, import_dotenv, import_edge_csv,
    import_firefox_csv, import_json_secrets, import_kdbx_with_limits, inspect_backup_header,
    restore_engine_backup,
};
use dern_pairing::{
    JoinerHooks, MailboxChannel, PairingTicket, SponsorHooks, drive_joiner, drive_sponsor,
};
use dern_session::clipboard::{ClipboardKind, SENSITIVE_CLIPBOARD_TTL_SECS};
use dern_session::fields::{self, FieldSpecification};
use dern_session::files::attachment_file_name;
use dern_session::policy::{DEFAULT_BACKGROUND_GRACE_SECS, DEFAULT_IDLE_TTL_SECS};
use dern_session::{Decision, Generation, Guard, SessionPolicy, SessionState, UnlockOrigin};
use dern_store::{
    AccountProfile, KeyringContents, OAuthSession, PassphraseProtector, SessionConfig,
    TursoTrustStore, sealed_scheme,
};
use dern_watchtower::hibp::BreachChecker;
use dern_watchtower::{
    OAuthSessionStatus, VaultAuditInput, WatchtowerCategory, WatchtowerConfig, WatchtowerEngine,
    WatchtowerFinding, WatchtowerInput, WatchtowerReport, WatchtowerSeverity,
};
use qrcode::QrCode;
use rand::Rng as _;
use rand::rngs::OsRng;
use serde::Deserialize;
use tokio::sync::{Mutex, oneshot, watch};
use tokio::task::JoinHandle;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::attempts::{FileAttemptStore, UnlockAttempts, is_wrong_secret};
use crate::clipboard::DesktopClipboard;
use crate::clock::{BootClockSource, moment};
use crate::state::{
    AccountCheckDto, ApprovalCoordinator, ApprovalKindDto, ApprovalRequestDto, AttachmentMetaDto,
    BackupExportSummaryDto, BackupHeaderDto, ClipboardStatusDto, ConfigFileDiffDto,
    ConflictBranchDto, CueEvalPreviewDto, CustomFieldDto, CustomSectionDto, DesktopError,
    DesktopStatusDto, DeviceTreeDto, DeviceTreeNodeDto, FieldDiffDto, FieldSpecDto,
    GeneratedSecretDto, GeneratorHistorySummaryDto, GeneratorInput, GeneratorStrengthDto,
    ImportApplyReportDto, ImportConflictDto, ImportConflictPolicyDto, ImportFormatDto,
    ImportItemPreviewDto, ImportOverrideInput, ImportPlannedVaultDto, ImportPreviewDto,
    ImportPreviewInput, ImportWarningDto, ItemConflictDto, ItemDetailDto, ItemFieldDto,
    ItemSummaryDto, ItemTypeSpecDto, ItemVersionDto, LockReasonDto, MemberDto, OnboardingInitInput,
    OnboardingInitResultDto, OnboardingPairInput, OnboardingRecoverInput,
    OnboardingRecoverResultDto, PairingSessionDto, PasskeySummaryDto, ProfileSummaryDto,
    ProtectorKind, PutItemInput, QrMatrixDto, ReauthInput, Result, RevealedFieldDto,
    RevealedGeneratorEntryDto, SavedAttachmentDto, SavedFilesFolderDto, SignInSessionDto, TotpDto,
    UnlockInput, VaultConfigDto, VaultSummaryDto, WatchtowerFindingDto, WatchtowerRelatedItemDto,
    WatchtowerReportDto, WatchtowerSummaryDto, is_unrevealable_field, mask_secret_preview,
    redact_evaluated_value_with_specs,
};

const DEFAULT_PLC: &str = "https://plc.directory";
/// The idle timeout a desktop session has unless the user picks another:
/// the one every client shares.
const DESKTOP_DEFAULT_IDLE_TTL: Duration = Duration::from_secs(DEFAULT_IDLE_TTL_SECS);
/// How often the session timer checks the deadlines and the clipboard.
pub const SESSION_TICK: Duration = Duration::from_secs(1);
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(600);
/// What an unrevealable field (a passkey private key) holds while a derived
/// value is evaluated for reveal. Non-empty, as `#Passkey.privateKey` asks.
const UNREVEALABLE_PLACEHOLDER: &str = "unrevealable";

const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{|}~";
/// Largest file read from another password manager.
const MAX_IMPORT_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Stands for a masked field the editor left untouched.
const PRESERVED_FIELD: &str = "__DERN_PRESERVE__";

/// Builds an item's new content from its current one.
pub type RichItemEdit = Box<dyn FnOnce(&ItemPlaintext) -> dern_core::Result<RichItemInput> + Send>;

/// Object-safe engine boundary abstracting `Engine<N, T, C>` for both live
/// PDS/Turso production runtime and deterministic in-memory cryptographic tests.
#[async_trait]
pub trait EnginePort: Send + Sync {
    /// Active account DID.
    fn did(&self) -> &str;
    /// Current device identifier.
    fn device_id(&self) -> DeviceId;
    /// Current device name.
    fn device_name(&self) -> &str;
    /// Current device kind.
    fn device_kind(&self) -> DeviceKind;
    /// Current Unix timestamp according to the engine clock.
    fn now_secs(&self) -> u64;
    /// Lists visible vaults.
    async fn list_vaults(&self) -> Result<Vec<VaultRef>>;
    /// Syncs and verifies a vault.
    async fn open_vault(&self, vault: &VaultRef) -> Result<VaultView>;
    /// Reads a cached or synced vault view.
    async fn read_vault(&self, vault: &VaultRef) -> Result<VaultView>;
    /// Searches the local encrypted item index.
    async fn search_items(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>>;
    /// Reads and evaluates an item.
    async fn read_item(&self, vault: &VaultRef, name: &str) -> Result<ResolvedItem>;
    /// Creates an item, refusing a name already in use.
    async fn create_rich_item(&self, vault: &VaultRef, input: RichItemInput) -> Result<ItemRecord>;
    /// Edits an item in place, refusing if it changed since `version`.
    async fn update_rich_item(
        &self,
        vault: &VaultRef,
        item_id: &str,
        version: u64,
        edit: RichItemEdit,
    ) -> Result<ItemRecord>;
    /// Soft-deletes an item into Trash.
    async fn trash_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord>;
    /// Restores a trashed item.
    async fn restore_trashed_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord>;
    /// Permanently purges a trashed item.
    async fn purge_trashed_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord>;
    /// Deletes an item immediately.
    async fn delete_item(&self, vault: &VaultRef, name: &str) -> Result<()>;
    /// Sets favourite flag.
    async fn set_item_favorite(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        favorite: bool,
    ) -> Result<ItemRecord>;
    /// Sets archived flag.
    async fn set_item_archived(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        archived: bool,
    ) -> Result<ItemRecord>;
    /// Verified version history for an item.
    async fn item_history(&self, vault: &VaultRef, name_or_id: &str) -> Result<Vec<ViewItem>>;
    /// Restores an item to a verified historical version.
    async fn restore_version(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        version: u64,
    ) -> Result<ItemRecord>;
    /// Lists concurrent conflicts in a vault.
    async fn list_conflicts(&self, vault: &VaultRef) -> Result<Vec<ItemConflict>>;
    /// Resolves a conflict by promoting an existing branch digest.
    async fn resolve_conflict_with_branch(
        &self,
        vault: &VaultRef,
        item_id: &str,
        digest: [u8; 32],
    ) -> Result<ItemRecord>;
    /// Resolves a conflict with a merged item input.
    async fn resolve_conflict(
        &self,
        vault: &VaultRef,
        item_id: &str,
        chosen: RichItemInput,
    ) -> Result<ItemRecord>;
    /// Encrypts and uploads an item attachment.
    async fn upload_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef>;
    /// Downloads, verifies, and decrypts an attachment.
    async fn download_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<(AttachmentRef, Zeroizing<Vec<u8>>)>;
    /// Detaches an attachment from an item.
    async fn delete_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<ItemRecord>;
    /// Reads a vault's CUE config module.
    async fn config(&self, vault: &VaultRef) -> Result<Option<VaultConfig>>;
    /// Replaces a vault's CUE config module with optimistic concurrency.
    async fn put_config(
        &self,
        vault: &VaultRef,
        module: ConfigModule,
        base: Option<u64>,
    ) -> Result<u64>;
    /// Lists certified and revoked devices for this account.
    async fn devices(&self) -> Result<VerifiedAccount>;
    /// Returns this device's vouching certifier (for sponsoring a new device).
    async fn vouching_certifier(&self) -> Result<(RootRecord, Certifier)>;
    /// Returns this account's root record and own device cert.
    async fn my_records(&self) -> Result<(RootRecord, DeviceRecord)>;
    /// Publishes a newly certified device record.
    async fn publish_device(&self, cert: &DeviceRecord) -> Result<()>;
    /// Wraps vault keys to a newly paired full device.
    async fn wrap_for_new_device(&self, device: &DevicePublic) -> Result<usize>;
    /// Revokes a device and rotates owned vaults.
    async fn revoke_device(&self, account: &AccountKeys, device: &DeviceId) -> Result<Vec<String>>;
    /// Opens a shared pairing mailbox on this account's PDS/network.
    async fn open_pairing_channel(
        &self,
        secret: &dern_core::pairing::PairingSecret,
        role: PairingRole,
    ) -> Result<MailboxChannel<'static>>;
    /// Creates a new vault.
    async fn create_vault(
        &self,
        name: &str,
        policy: SpacePolicy,
        skey: Option<&str>,
    ) -> Result<VaultRef>;
    /// Resolves a handle to DID.
    async fn resolve_handle(&self, handle: &str) -> Result<String>;
    /// Checks published root fingerprint for a DID.
    async fn published_anchor(&self, did: &str) -> Result<TrustAnchor>;
    /// Whether DID's root key is pinned.
    async fn is_confirmed(&self, did: &str) -> Result<bool>;
    /// Confirms and pins an account's root key.
    async fn confirm_account(&self, anchor: &TrustAnchor) -> Result<VerifiedAccount>;
    /// Shares a vault with a confirmed member + role + optional expiry.
    async fn share(
        &self,
        vault: &VaultRef,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<()>;
    /// Removes a member and rotates the vault key.
    async fn unshare(&self, vault: &VaultRef, did: &str) -> Result<u64>;
    /// Sweeps expired grants and revoked member devices.
    async fn sweep_auto(&self, vault: &VaultRef) -> Result<(Vec<String>, bool, Option<u64>)>;
    /// Rotates a vault's key.
    async fn rotate(&self, vault: &VaultRef) -> Result<u64>;
    /// Joins a shared vault with optional trust anchor.
    async fn join_vault(&self, vault: &VaultRef, trust: Option<&TrustAnchor>) -> Result<VaultView>;
    /// Accepts a `dern://join/...` deep link.
    async fn accept_invite_link(&self, link: &str) -> Result<VaultView>;
    /// Creates a `dern://join/...` invite link for a vault.
    async fn create_invite_link(&self, vault: &VaultRef) -> Result<String>;
    /// Returns this account's trust anchor.
    async fn trust_anchor(&self) -> Result<TrustAnchor>;
    /// Verify a hardware key before a root-authorised operation.
    async fn authorise_key(&self) -> Result<AccountKeys>;
    /// Lists cached/known vault references from the local encrypted trust store.
    async fn known_vaults(&self) -> Result<Vec<VaultRef>>;
    /// Syncs the encrypted `AccountIndex` (`dern.index`) from the Personal vault.
    async fn sync_account_index(&self) -> Result<AccountIndex>;
    /// Writes `index` into the encrypted `AccountIndex` (`dern.index`).
    async fn push_account_index(&self, index: &AccountIndex) -> Result<()>;
    /// Records one generated secret in the encrypted local generator history.
    async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()>;
    /// Lists locally generated secrets from encrypted Turso history (pruned past 30d).
    async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>>;
    /// Permanently clears all locally recorded generator history.
    async fn clear_generated_history(&self) -> Result<()>;
    /// Builds a [`VaultAuditInput`] from a verified [`VaultView`].
    async fn vault_audit_input(&self, view: &VaultView) -> Result<VaultAuditInput>;
    /// Applies a parsed [`ImportBatch`] into this engine.
    async fn apply_import(
        &self,
        batch: &ImportBatch,
        options: &ApplyOptions,
    ) -> Result<ApplyReport>;
    /// Collects all readable vaults, items, passkeys, and decrypted attachments into an [`ImportBatch`].
    async fn collect_backup_batch(&self) -> Result<ImportBatch>;
    /// Restores a `.dern-backup` archive into this engine.
    async fn restore_engine_backup(
        &self,
        backup_bytes: &[u8],
        backup_password: &str,
        options: &ApplyOptions,
    ) -> Result<(BackupHeader, ApplyReport)>;
}

#[async_trait]
impl<N, T, C> EnginePort for Engine<N, T, C>
where
    N: Network + PairingMailbox + Clone + 'static,
    T: TrustStore + 'static,
    C: Clock + 'static,
{
    fn did(&self) -> &str {
        &self.identity().did
    }

    fn device_id(&self) -> DeviceId {
        self.identity().device.id()
    }

    fn device_name(&self) -> &str {
        &self.identity().name
    }

    fn device_kind(&self) -> DeviceKind {
        self.identity().kind
    }

    fn now_secs(&self) -> u64 {
        SystemClock.now()
    }

    async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        Ok(Engine::list_vaults(self).await?)
    }

    async fn open_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        Ok(Engine::open_vault(self, vault).await?)
    }

    async fn read_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        Ok(Engine::read_vault(self, vault).await?)
    }

    async fn search_items(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>> {
        Ok(Engine::search_items(self, vault, query, include_archived, include_trashed).await?)
    }

    async fn read_item(&self, vault: &VaultRef, name: &str) -> Result<ResolvedItem> {
        Ok(Engine::read_item(self, vault, name).await?)
    }

    async fn create_rich_item(&self, vault: &VaultRef, input: RichItemInput) -> Result<ItemRecord> {
        Ok(Engine::create_rich_item(self, vault, input).await?)
    }

    async fn update_rich_item(
        &self,
        vault: &VaultRef,
        item_id: &str,
        version: u64,
        edit: RichItemEdit,
    ) -> Result<ItemRecord> {
        Ok(Engine::update_rich_item(self, vault, item_id, version, edit).await?)
    }

    async fn trash_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord> {
        Ok(Engine::trash_item(self, vault, name_or_id).await?)
    }

    async fn restore_trashed_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord> {
        Ok(Engine::restore_trashed_item(self, vault, name_or_id).await?)
    }

    async fn purge_trashed_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord> {
        Ok(Engine::purge_trashed_item(self, vault, name_or_id).await?)
    }

    async fn delete_item(&self, vault: &VaultRef, name: &str) -> Result<()> {
        Ok(Engine::delete_item(self, vault, name).await?)
    }

    async fn set_item_favorite(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        favorite: bool,
    ) -> Result<ItemRecord> {
        Ok(Engine::set_item_favorite(self, vault, name_or_id, favorite).await?)
    }

    async fn set_item_archived(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        archived: bool,
    ) -> Result<ItemRecord> {
        Ok(Engine::set_item_archived(self, vault, name_or_id, archived).await?)
    }

    async fn item_history(&self, vault: &VaultRef, name_or_id: &str) -> Result<Vec<ViewItem>> {
        Ok(Engine::item_history(self, vault, name_or_id).await?)
    }

    async fn restore_version(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        version: u64,
    ) -> Result<ItemRecord> {
        Ok(Engine::restore_version(self, vault, name_or_id, version).await?)
    }

    async fn list_conflicts(&self, vault: &VaultRef) -> Result<Vec<ItemConflict>> {
        Ok(Engine::list_conflicts(self, vault).await?)
    }

    async fn resolve_conflict_with_branch(
        &self,
        vault: &VaultRef,
        item_id: &str,
        digest: [u8; 32],
    ) -> Result<ItemRecord> {
        Ok(Engine::resolve_conflict_with_branch(self, vault, item_id, digest).await?)
    }

    async fn resolve_conflict(
        &self,
        vault: &VaultRef,
        item_id: &str,
        chosen: RichItemInput,
    ) -> Result<ItemRecord> {
        Ok(Engine::resolve_conflict(self, vault, item_id, chosen).await?)
    }

    async fn upload_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        Ok(
            Engine::upload_attachment(self, vault, item_name_or_id, filename, mime_type, data)
                .await?,
        )
    }

    async fn download_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<(AttachmentRef, Zeroizing<Vec<u8>>)> {
        Ok(Engine::download_attachment(self, vault, item_name_or_id, blob_id).await?)
    }

    async fn delete_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<ItemRecord> {
        Ok(Engine::delete_attachment(self, vault, item_name_or_id, blob_id).await?)
    }

    async fn config(&self, vault: &VaultRef) -> Result<Option<VaultConfig>> {
        Ok(Engine::config(self, vault).await?)
    }

    async fn put_config(
        &self,
        vault: &VaultRef,
        module: ConfigModule,
        base: Option<u64>,
    ) -> Result<u64> {
        Ok(Engine::put_config(self, vault, module, base).await?)
    }

    async fn devices(&self) -> Result<VerifiedAccount> {
        Ok(Engine::devices(self).await?)
    }

    async fn vouching_certifier(&self) -> Result<(RootRecord, Certifier)> {
        Ok(Engine::vouching_certifier(self).await?)
    }

    async fn my_records(&self) -> Result<(RootRecord, DeviceRecord)> {
        Ok(Engine::my_records(self).await?)
    }

    async fn publish_device(&self, cert: &DeviceRecord) -> Result<()> {
        Ok(Engine::publish_device(self, cert).await?)
    }

    async fn wrap_for_new_device(&self, device: &DevicePublic) -> Result<usize> {
        Ok(Engine::wrap_for_new_device(self, device).await?)
    }

    async fn revoke_device(&self, account: &AccountKeys, device: &DeviceId) -> Result<Vec<String>> {
        let outcome = Engine::revoke_device(self, account, device).await?;
        Ok(outcome
            .rotated
            .into_iter()
            .map(|v| v.as_str().to_owned())
            .collect())
    }

    async fn open_pairing_channel(
        &self,
        secret: &dern_core::pairing::PairingSecret,
        role: PairingRole,
    ) -> Result<MailboxChannel<'static>> {
        let mailbox: Arc<dyn PairingMailbox> = Arc::new(self.network().clone());
        Ok(MailboxChannel::open_shared(mailbox, secret, role).await?)
    }

    async fn create_vault(
        &self,
        name: &str,
        policy: SpacePolicy,
        skey: Option<&str>,
    ) -> Result<VaultRef> {
        Ok(Engine::create_vault(self, name, policy, skey).await?)
    }

    async fn resolve_handle(&self, handle: &str) -> Result<String> {
        Ok(self.network().resolve_handle(handle).await?)
    }

    async fn published_anchor(&self, did: &str) -> Result<TrustAnchor> {
        Ok(Engine::published_anchor(self, did).await?)
    }

    async fn is_confirmed(&self, did: &str) -> Result<bool> {
        Ok(Engine::is_confirmed(self, did).await?)
    }

    async fn confirm_account(&self, anchor: &TrustAnchor) -> Result<VerifiedAccount> {
        Ok(Engine::confirm_account(self, anchor).await?)
    }

    async fn share(
        &self,
        vault: &VaultRef,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<()> {
        Ok(Engine::share(self, vault, did, role, expires_at).await?)
    }

    async fn unshare(&self, vault: &VaultRef, did: &str) -> Result<u64> {
        Ok(Engine::unshare(self, vault, did).await?)
    }

    async fn sweep_auto(&self, vault: &VaultRef) -> Result<(Vec<String>, bool, Option<u64>)> {
        let outcome = Engine::sweep_auto(self, vault).await?;
        Ok((
            outcome.removed,
            outcome.rotated_for_revocations,
            outcome.new_epoch,
        ))
    }

    async fn rotate(&self, vault: &VaultRef) -> Result<u64> {
        Ok(Engine::rotate(self, vault).await?)
    }

    async fn join_vault(&self, vault: &VaultRef, trust: Option<&TrustAnchor>) -> Result<VaultView> {
        Ok(Engine::join_vault(self, vault, trust).await?)
    }

    async fn accept_invite_link(&self, link: &str) -> Result<VaultView> {
        Ok(Engine::accept_invite_link(self, link).await?)
    }

    async fn create_invite_link(&self, vault: &VaultRef) -> Result<String> {
        Ok(Engine::create_invite_link(self, vault).await?)
    }

    async fn trust_anchor(&self) -> Result<TrustAnchor> {
        Ok(Engine::trust_anchor(self).await?)
    }

    async fn authorise_key(&self) -> Result<AccountKeys> {
        let key = dern_ctap::existing(self.did())
            .map_err(|_| DesktopError::Unauthorized("Hardware key verification failed".into()))?;
        let signed = key.signed.clone();
        Ok(self.authorise_passkey(key.proof(&signed)).await?)
    }

    async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        Ok(self.trust().known_vaults().await?)
    }

    async fn sync_account_index(&self) -> Result<AccountIndex> {
        Ok(Engine::sync_account_index(self).await?)
    }

    async fn push_account_index(&self, index: &AccountIndex) -> Result<()> {
        let _ = Engine::push_account_index(self, index).await?;
        Ok(())
    }

    async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()> {
        Ok(self.trust().record_generated(entry).await?)
    }

    async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>> {
        Ok(self.trust().generated_history(now, limit).await?)
    }

    async fn clear_generated_history(&self) -> Result<()> {
        Ok(self.trust().clear_generated_history().await?)
    }

    async fn vault_audit_input(&self, view: &VaultView) -> Result<VaultAuditInput> {
        Ok(VaultAuditInput::from_view(view, self.did(), self.trust()).await?)
    }

    async fn apply_import(
        &self,
        batch: &ImportBatch,
        options: &ApplyOptions,
    ) -> Result<ApplyReport> {
        Ok(apply_import(self, batch, options).await?)
    }

    async fn collect_backup_batch(&self) -> Result<ImportBatch> {
        Ok(collect_engine_batch(self).await?)
    }

    async fn restore_engine_backup(
        &self,
        backup_bytes: &[u8],
        backup_password: &str,
        options: &ApplyOptions,
    ) -> Result<(BackupHeader, ApplyReport)> {
        Ok(restore_engine_backup(self, backup_bytes, backup_password, options).await?)
    }
}

/// Unlocked per-account engine session stored in Rust memory only.
pub struct UnlockedSession {
    contents: ZeroizingKeyringWrapper,
    engines: BTreeMap<String, Arc<dyn EnginePort>>,
    protector: Option<Arc<AnyAgentProtector>>,
    keyring_store: Option<AgentKeyringStore>,
    /// Optional per-DID test/recovery account keys (never exported over IPC).
    account_keys: BTreeMap<String, AccountKeys>,
    /// Parsed import batches staged for dry-run preview (wiped & zeroized on lock).
    staged_imports: BTreeMap<String, ImportBatch>,
    /// Cached `AccountIndex::watchtower_dismissals` for offline resilience.
    cached_dismissals: BTreeSet<String>,
    /// Optional explicit factory rebuild hook for `LiveDesktopFactory`.
    live_db_path: Option<PathBuf>,
    idle_ttl: Duration,
    last_activity_mono: Duration,
    last_activity_wall: SystemTime,
    last_tick_mono: Duration,
    last_tick_wall: SystemTime,
}

struct ZeroizingKeyringWrapper(KeyringContents);

impl Drop for ZeroizingKeyringWrapper {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl UnlockedSession {
    /// Creates an in-memory [`UnlockedSession`] from pre-built engines and keys
    /// (for tests and mock onboarding factories).
    #[must_use]
    pub fn new_in_memory(
        contents: KeyringContents,
        engines: BTreeMap<String, Arc<dyn EnginePort>>,
        account_keys: BTreeMap<String, AccountKeys>,
    ) -> Self {
        let now_mono = Duration::ZERO;
        let now_wall = SystemTime::now();
        Self {
            contents: ZeroizingKeyringWrapper(contents),
            engines,
            protector: None,
            keyring_store: None,
            account_keys,
            staged_imports: BTreeMap::new(),
            cached_dismissals: BTreeSet::new(),
            live_db_path: None,
            idle_ttl: DESKTOP_DEFAULT_IDLE_TTL,
            last_activity_mono: now_mono,
            last_activity_wall: now_wall,
            last_tick_mono: now_mono,
            last_tick_wall: now_wall,
        }
    }

    fn active_engine(&self) -> Result<Arc<dyn EnginePort>> {
        let did = self
            .contents
            .0
            .active_did
            .as_deref()
            .ok_or(DesktopError::Locked)?;
        self.engines
            .get(did)
            .cloned()
            .ok_or_else(|| DesktopError::NotFound(format!("engine for {did}")))
    }

    fn zeroize_all(&mut self) {
        self.contents.0.zeroize();
        self.engines.clear();
        if let Some(p) = &self.protector {
            p.clear_cached_keys();
        }
        self.protector = None;
        self.keyring_store = None;
        self.account_keys.clear();
        self.staged_imports.clear();
        self.cached_dismissals.clear();
    }
}

impl Drop for UnlockedSession {
    fn drop(&mut self) {
        self.zeroize_all();
    }
}

/// Authenticated `ATProto` sign-in context kept strictly inside Rust memory.
#[derive(Clone)]
pub struct AuthenticatedSignIn {
    /// Handle or DID entered by the user.
    pub handle: String,
    /// Verified account DID.
    pub did: String,
    /// PLC directory base URL.
    pub plc: String,
    /// Resolved PDS base URL.
    pub pds: String,
    /// Whether Dern records already exist on the PDS for this DID.
    pub account_exists: bool,
    /// Verified root key fingerprint if an existing Dern account was found.
    pub root_fingerprint: Option<String>,
    /// Number of active devices found on an existing Dern account.
    pub active_device_count: Option<usize>,
    /// Persistable PDS session configuration (contains OAuth grant).
    pub session_config: SessionConfig,
    /// Live `ATProto` network adapter for immediate onboarding writes.
    pub network: Option<AtprotoNetwork>,
}

/// Active OAuth loopback sign-in handle held in [`DesktopBackend`].
pub struct PendingSignInHandle {
    /// Non-secret sign-in state polled by the UI.
    pub state: Arc<std::sync::Mutex<SignInSessionDto>>,
    /// Completed sign-in session held solely inside Rust.
    pub authenticated: Arc<Mutex<Option<AuthenticatedSignIn>>>,
    /// Channel for delivering a manually pasted callback query string.
    pub manual_tx: Arc<std::sync::Mutex<Option<oneshot::Sender<String>>>>,
    /// Channel for cancelling the in-flight loopback listener.
    pub cancel_tx: Arc<std::sync::Mutex<Option<oneshot::Sender<()>>>>,
    /// Bound loopback port for validating manual callback URLs.
    pub loopback_port: Option<u16>,
    /// Expected CSRF `state` token for validating manual callback URLs.
    pub expected_oauth_state: Option<Zeroizing<String>>,
}

impl PendingSignInHandle {
    /// A handle left in place of a sign-in a lock cancelled: the UI still
    /// reads its state, and nothing of the sign-in is reachable through it.
    fn cancelled_from(&self) -> Self {
        if let Some(tx) = self.cancel_tx.lock().expect("lock").take() {
            let _ = tx.send(());
        }
        self.manual_tx.lock().expect("lock").take();
        let mut state = self.state.lock().expect("lock").clone();
        "cancelled".clone_into(&mut state.state);
        state.auth_url = None;
        state.error = Some("cancelled because the desktop locked".to_owned());
        {
            let mut live = self.state.lock().expect("lock");
            "cancelled".clone_into(&mut live.state);
            live.auth_url = None;
        }
        Self {
            state: Arc::new(std::sync::Mutex::new(state)),
            authenticated: Arc::new(Mutex::new(None)),
            manual_tx: Arc::new(std::sync::Mutex::new(None)),
            cancel_tx: Arc::new(std::sync::Mutex::new(None)),
            loopback_port: None,
            expected_oauth_state: None,
        }
    }
}

/// Opens `url` in the system browser after validating it and scrubbing `DERN_*`
/// environment variables from the child process.
pub fn open_browser_url(url: &str) -> Result<()> {
    let validated =
        crate::commands::validate_launch_url(url).map_err(DesktopError::InvalidInput)?;
    launch_system_opener(std::ffi::OsStr::new(&validated))
}

/// Opens one of Dern's own folders of saved files in the system file
/// manager. The backend names the folder; nothing from the `WebView` is
/// turned into a path.
pub fn open_folder(directory: &Path) -> Result<()> {
    launch_system_opener(directory.as_os_str())
}

/// Hands `target` (a validated URL or a Dern-owned directory) to the
/// platform opener, scrubbing `DERN_*` environment variables from the child
/// process. `DERN_NO_BROWSER` turns it into a no-op for headless runs.
fn launch_system_opener(target: &std::ffi::OsStr) -> Result<()> {
    if std::env::var_os("DERN_NO_BROWSER").is_some_and(|v| !v.is_empty()) {
        return Ok(());
    }
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let mut cmd = std::process::Command::new(opener);
    cmd.arg(target)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for (k, _) in std::env::vars_os() {
        let upper = k.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("DERN_") {
            cmd.env_remove(&k);
        }
    }
    cmd.spawn()
        .map_err(|e| DesktopError::Internal(format!("launching {opener}: {e}")))?;
    Ok(())
}

/// Asks the account's hardware security key for a fresh, user-verified
/// assertion and returns the account keys it releases. Every call prompts:
/// nothing is cached, so revoking a device or certifying one with the root
/// key always needs the key in hand.
#[async_trait]
pub trait HardwareKeyVerifier: Send + Sync {
    /// Verifies with the hardware key for `engine`'s account.
    async fn verify(&self, engine: &Arc<dyn EnginePort>) -> Result<AccountKeys>;
}

/// The production [`HardwareKeyVerifier`]: a CTAP2 assertion through
/// `dern-ctap`, verified by the engine.
pub struct CtapHardwareKeyVerifier;

#[async_trait]
impl HardwareKeyVerifier for CtapHardwareKeyVerifier {
    async fn verify(&self, engine: &Arc<dyn EnginePort>) -> Result<AccountKeys> {
        engine.authorise_key().await
    }
}

/// Factory unlocking an [`UnlockedSession`] from [`UnlockInput`].
#[async_trait]
pub trait DesktopFactory: Send + Sync {
    /// Inspects whether a keyring exists and its protection scheme.
    fn keyring_info(&self) -> Result<(bool, Option<String>)>;
    /// Lists supported OS protectors for this host.
    fn available_protectors(&self) -> Vec<ProtectorKind>;
    /// Unlocks the keyring / trust stores / engines for `input`.
    async fn unlock(
        &self,
        input: &UnlockInput,
        profile_did: Option<&str>,
    ) -> Result<UnlockedSession>;
    /// Checks that `passphrase` opens the keyring and that it holds the
    /// account `did`, as fresh re-authentication. A keyring sealed by an
    /// OS protector has no passphrase, so this fails for it.
    async fn verify_passphrase(&self, _passphrase: &str, _did: &str) -> Result<()> {
        Err(DesktopError::Unsupported(
            "passphrase re-authentication is not supported by this backend factory".into(),
        ))
    }
    /// Joins a new device into an account via `JoinerHooks` persistence.
    async fn join_enroll(
        &self,
        _identity: &LocalIdentity,
        _root: &RootRecord,
        _label: &str,
    ) -> Result<()> {
        Err(DesktopError::Unsupported(
            "joiner enrollment requires an unlocked or initialized keyring".into(),
        ))
    }
    /// Starts an interactive `ATProto` OAuth loopback sign-in session.
    async fn start_oauth_sign_in(
        &self,
        _handle: &str,
        _plc_url: Option<&str>,
        _pds_url: Option<&str>,
    ) -> Result<PendingSignInHandle> {
        Err(DesktopError::Unsupported(
            "OAuth sign-in is not supported by this backend factory".into(),
        ))
    }
    /// Creates a brand-new hardware key account after OAuth sign-in.
    async fn complete_onboarding_init(
        &self,
        _auth: &AuthenticatedSignIn,
        _input: &OnboardingInitInput,
    ) -> Result<(UnlockedSession, String)> {
        Err(DesktopError::Unsupported(
            "hardware key account initialization is not supported by this backend factory".into(),
        ))
    }
    /// Recovers an existing Dern account onto this device after OAuth sign-in.
    async fn complete_onboarding_recover(
        &self,
        _auth: &AuthenticatedSignIn,
        _input: &OnboardingRecoverInput,
    ) -> Result<(UnlockedSession, Vec<String>)> {
        Err(DesktopError::Unsupported(
            "account recovery is not supported by this backend factory".into(),
        ))
    }
    /// Validates a keyring passphrase before starting onboarding pairing.
    fn verify_onboarding_passphrase(&self, keyring_passphrase: &str) -> Result<()> {
        if keyring_passphrase.chars().count() < 8 {
            return Err(DesktopError::InvalidInput(
                "keyring passphrase must be at least 8 characters".into(),
            ));
        }
        Ok(())
    }
    /// Opens a pairing mailbox channel for an onboarding OAuth session.
    async fn open_onboarding_pairing_channel(
        &self,
        _auth: &AuthenticatedSignIn,
        _secret: &dern_core::pairing::PairingSecret,
    ) -> Result<MailboxChannel<'static>> {
        Err(DesktopError::Unsupported(
            "onboarding pairing is not supported by this backend factory".into(),
        ))
    }
    /// Persists a newly paired device identity and returns an unlocked session.
    async fn finish_onboarding_pairing(
        &self,
        _auth: &AuthenticatedSignIn,
        _keyring_passphrase: Zeroizing<String>,
        _identity: LocalIdentity,
        _root: RootRecord,
    ) -> Result<UnlockedSession> {
        Err(DesktopError::Unsupported(
            "onboarding pairing persistence is not supported by this backend factory".into(),
        ))
    }
}

/// Production [`DesktopFactory`] backed by [`AgentKeyringStore`],
/// [`TursoTrustStore`], [`AtprotoNetwork`], and [`CueEvaluator`].
pub struct LiveDesktopFactory {
    home: PathBuf,
}

impl LiveDesktopFactory {
    /// Creates a factory rooted at Dern's home directory.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    fn keyring_path(&self) -> PathBuf {
        self.home.join("keyring.json")
    }

    fn db_path(&self) -> PathBuf {
        self.home.join("dern.db")
    }
}

fn to_oauth_grant(o: &OAuthSession) -> OAuthGrant {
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

fn from_oauth_grant(g: &OAuthGrant) -> OAuthSession {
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

fn devnet_env_enabled() -> bool {
    std::env::var_os("DERN_DEVNET").is_some_and(|v| !v.is_empty())
}

fn allow_insecure_xrpc(pds: Option<&str>) -> bool {
    devnet_env_enabled() || pds.is_some_and(is_loopback_http)
}

fn allow_insecure_plc(plc: &str) -> bool {
    devnet_env_enabled() || is_loopback_http(plc)
}

async fn build_live_network(
    session_cfg: &SessionConfig,
    store: AgentKeyringStore,
    protector: Arc<AnyAgentProtector>,
) -> Result<AtprotoNetwork> {
    let insecure_xrpc = allow_insecure_xrpc(Some(&session_cfg.pds));
    let insecure_plc = allow_insecure_plc(&session_cfg.plc);
    let xrpc = Xrpc::new().with_insecure_local(insecure_xrpc);
    let resolver = Arc::new(
        PlcResolver::new(&session_cfg.plc)
            .with_insecure_plc(insecure_plc)
            .with_insecure_local(insecure_xrpc),
    );
    let session = if let Some(oauth) = &session_cfg.oauth {
        let grant_sink: GrantSink = Arc::new(move |grant: OAuthGrant| {
            let store = store.clone();
            let protector = Arc::clone(&protector);
            Box::pin(async move {
                let join = tokio::task::spawn_blocking(move || -> dern_core::Result<()> {
                    store
                        .update(protector.as_ref(), |contents| {
                            if let Some(profile) = contents.profiles.get_mut(&grant.did)
                                && let Some(s) = profile.session.as_mut()
                            {
                                s.oauth = Some(from_oauth_grant(&grant));
                                contents.sync_active_profile();
                                return Ok(());
                            }
                            if let Some(stored) =
                                contents.session.as_mut().and_then(|s| s.oauth.as_mut())
                                && stored.did == grant.did
                            {
                                *stored = from_oauth_grant(&grant);
                            }
                            Ok(())
                        })
                        .map_err(|e| dern_core::Error::port("keyring", e))
                })
                .await;
                match join {
                    Ok(res) => res,
                    Err(e) => Err(dern_core::Error::port(
                        "keyring",
                        format!("persisting OAuth grant failed: {e}"),
                    )),
                }
            })
        });
        Session::oauth(xrpc, to_oauth_grant(oauth), Some(grant_sink))
            .map_err(|e| DesktopError::Internal(format!("resuming OAuth session: {e}")))?
    } else {
        Session::login(
            xrpc,
            &session_cfg.pds,
            &session_cfg.identifier,
            &session_cfg.password,
        )
        .await
        .map_err(|e| DesktopError::Internal(format!("signing in to {}: {e}", session_cfg.pds)))?
    };
    Ok(AtprotoNetwork::new(session, resolver))
}

async fn build_live_engine(
    identity: LocalIdentity,
    session_cfg: &SessionConfig,
    db_key: &dern_core::crypto::SymmetricKey,
    db_path: &Path,
    store: AgentKeyringStore,
    protector: Arc<AnyAgentProtector>,
) -> Result<Arc<dyn EnginePort>> {
    let net = build_live_network(session_cfg, store, protector).await?;
    let trust = TursoTrustStore::open(db_path, db_key).await?;
    let engine =
        Engine::new(net, trust, SystemClock, identity).with_evaluator(Arc::new(CueEvaluator));
    Ok(Arc::new(engine))
}

/// Builds the content to save from an editor's input. `current` is the item
/// being edited, which holds the values the editor only showed masked.
fn edited_item(
    input: &PutItemInput,
    current: Option<&ItemPlaintext>,
) -> dern_core::Result<RichItemInput> {
    let missing =
        || dern_core::Error::Protocol("the edit keeps a value the item does not have".into());
    let mut fields = BTreeMap::new();
    for (key, value) in &input.fields {
        let key = key.trim();
        if key.is_empty() || value.is_empty() {
            continue;
        }
        let value = if value == PRESERVED_FIELD {
            current
                .and_then(|item| item.fields.get(key))
                .ok_or_else(missing)?
        } else {
            value
        };
        fields.insert(key.to_owned(), value.clone());
    }

    let (mut sections, shown): (Vec<CustomSection>, Vec<CustomSection>) = current
        .map_or_else(Vec::new, |item| item.sections.clone())
        .into_iter()
        .partition(|section| section.title == dern_core::item::PASSKEY_SECTION_TITLE);
    for section in &input.sections {
        if section.title == dern_core::item::PASSKEY_SECTION_TITLE {
            continue;
        }
        let mut fields = Vec::with_capacity(section.fields.len());
        for field in &section.fields {
            let value = match field.preserved_from {
                Some(at) => shown
                    .get(at.section)
                    .and_then(|section| section.fields.get(at.field))
                    .map(|field| &field.value)
                    .ok_or_else(missing)?,
                None => &field.value,
            };
            let label = field.label.trim();
            if label.is_empty() && value.is_empty() {
                continue;
            }
            fields.push(CustomField {
                label: label.to_owned(),
                value: value.clone(),
                kind: field.kind,
            });
        }
        sections.push(CustomSection {
            title: section.title.trim().to_owned(),
            fields,
        });
    }

    Ok(RichItemInput {
        name: input.name.trim().to_owned(),
        kind: ItemType::parse(input.kind.trim())?,
        fields,
        notes: input.notes.clone().filter(|n| !n.trim().is_empty()),
        tags: input.tags.clone(),
        favorite: input.favorite,
        archived: input.archived,
        urls: input.urls.clone(),
        sections,
        attachments: current.map_or_else(Vec::new, |item| item.attachments.clone()),
    })
}

fn protector_for_input(input: &UnlockInput) -> Result<Arc<AnyAgentProtector>> {
    match input {
        UnlockInput::Passphrase { passphrase } => {
            let p = PassphraseProtector::new(passphrase.clone())?;
            Ok(Arc::new(AnyAgentProtector::Passphrase(p)))
        }
        UnlockInput::SystemProtector { protector } => match protector {
            ProtectorKind::Passphrase => Err(DesktopError::InvalidInput(
                "passphrase protector requires a passphrase".into(),
            )),
            ProtectorKind::TouchId => {
                let p = MacOsKeychainProtector::new("academy.rawkode.dern", "keyring", true)?;
                Ok(Arc::new(AnyAgentProtector::MacOsKeychain(p)))
            }
            ProtectorKind::SecretService => {
                let p = LinuxSecretServiceProtector::new(
                    "academy.rawkode.dern",
                    "keyring",
                    LinuxKeyringBackend::Auto,
                )?;
                Ok(Arc::new(AnyAgentProtector::LinuxSecretService(p)))
            }
            ProtectorKind::WindowsDpapi => {
                let p = WindowsDpapiProtector::new("academy.rawkode.dern", None)?;
                Ok(Arc::new(AnyAgentProtector::WindowsDpapi(p)))
            }
            ProtectorKind::Fido2 => {
                let device =
                    std::env::var("DERN_FIDO2_DEVICE").unwrap_or_else(|_| "auto".to_owned());
                let cred_b64 = std::env::var("DERN_FIDO2_CREDENTIAL_ID").map_err(|_| {
                    DesktopError::Unsupported(
                        "FIDO2 credential ID not configured (set DERN_FIDO2_CREDENTIAL_ID)".into(),
                    )
                })?;
                let cred = BASE64_URL
                    .decode(cred_b64.as_bytes())
                    .or_else(|_| BASE64_STD.decode(cred_b64.as_bytes()))
                    .map_err(|e| {
                        DesktopError::InvalidInput(format!("invalid FIDO2 credential: {e}"))
                    })?;
                let p = Fido2HmacSecretProtector::new(
                    "academy.rawkode.dern",
                    cred,
                    None,
                    Arc::new(Fido2TokenCliDriver::new(Some(device))),
                )?;
                Ok(Arc::new(AnyAgentProtector::Fido2HmacSecret(p)))
            }
        },
    }
}

/// Lists platform-appropriate protectors for the host OS.
#[must_use]
pub fn host_available_protectors() -> Vec<ProtectorKind> {
    #[cfg(target_os = "macos")]
    {
        vec![
            ProtectorKind::Passphrase,
            ProtectorKind::TouchId,
            ProtectorKind::Fido2,
        ]
    }
    #[cfg(target_os = "windows")]
    {
        vec![
            ProtectorKind::Passphrase,
            ProtectorKind::WindowsDpapi,
            ProtectorKind::Fido2,
        ]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        vec![
            ProtectorKind::Passphrase,
            ProtectorKind::SecretService,
            ProtectorKind::Fido2,
        ]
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

impl LiveDesktopFactory {
    async fn load_or_init_keyring(
        &self,
        protector: Arc<AnyAgentProtector>,
    ) -> Result<(AgentKeyringStore, KeyringContents, bool)> {
        let store = AgentKeyringStore::new(self.keyring_path());
        let db_path = self.db_path();
        let (contents, is_first) =
            tokio::task::spawn_blocking(move || -> Result<(KeyringContents, bool)> {
                let mut contents = if store.sealed_scheme()?.is_some() {
                    let mut loaded = store.load(protector.as_ref())?;
                    loaded.sync_active_profile();
                    loaded
                } else {
                    KeyringContents::fresh()
                };
                let is_first = contents.profiles().is_empty() && contents.identity.is_none();
                if is_first {
                    if contents.state == DeviceState::Pairing {
                        contents.state = contents.state.handle(DeviceEvent::PairingFailed)?.0;
                    }
                    TursoTrustStore::discard(&db_path)?;
                }
                Ok((contents, is_first))
            })
            .await
            .map_err(|e| DesktopError::Internal(format!("keyring load task failed: {e}")))??;
        Ok((
            AgentKeyringStore::new(self.keyring_path()),
            contents,
            is_first,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn persist_and_build_session(
        &self,
        store: AgentKeyringStore,
        protector: Arc<AnyAgentProtector>,
        mut contents: KeyringContents,
        is_first: bool,
        identity: LocalIdentity,
        device_state: DeviceState,
        session_cfg: SessionConfig,
    ) -> Result<UnlockedSession> {
        let did = identity.did.clone();
        let label = default_profile_label(Some(&session_cfg), is_first);
        contents.add_profile(AccountProfile::new(
            label,
            did.clone(),
            Some(identity.clone()),
            device_state,
            Some(session_cfg.clone()),
        ))?;
        contents.switch_profile(&did)?;
        contents.sync_active_profile();

        let store_save = store.clone();
        let prot_save = Arc::clone(&protector);
        let contents_save = contents.clone();
        tokio::task::spawn_blocking(move || store_save.save(prot_save.as_ref(), &contents_save))
            .await
            .map_err(|e| DesktopError::Internal(format!("keyring save task failed: {e}")))??;

        let db_path = self.db_path();
        let engine = build_live_engine(
            identity,
            &session_cfg,
            &contents.db_key,
            &db_path,
            store.clone(),
            Arc::clone(&protector),
        )
        .await?;
        let mut engines = BTreeMap::new();
        engines.insert(did.clone(), engine);
        let now_mono = Duration::ZERO;
        let now_wall = SystemTime::now();
        Ok(UnlockedSession {
            contents: ZeroizingKeyringWrapper(contents),
            engines,
            protector: Some(protector),
            keyring_store: Some(store),
            account_keys: BTreeMap::new(),
            staged_imports: BTreeMap::new(),
            cached_dismissals: BTreeSet::new(),
            live_db_path: Some(db_path),
            idle_ttl: DESKTOP_DEFAULT_IDLE_TTL,
            last_activity_mono: now_mono,
            last_activity_wall: now_wall,
            last_tick_mono: now_mono,
            last_tick_wall: now_wall,
        })
    }
}

#[async_trait]
impl DesktopFactory for LiveDesktopFactory {
    fn keyring_info(&self) -> Result<(bool, Option<String>)> {
        let scheme = sealed_scheme(&self.keyring_path())?;
        Ok((scheme.is_some(), scheme))
    }

    async fn verify_passphrase(&self, passphrase: &str, did: &str) -> Result<()> {
        let store = AgentKeyringStore::new(self.keyring_path());
        let protector =
            AnyAgentProtector::Passphrase(PassphraseProtector::new(passphrase.to_owned())?);
        let did = did.to_owned();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut contents = store.load(&protector)?;
            contents.sync_active_profile();
            let holds_account = contents.profile(&did).is_some_and(|p| p.identity.is_some())
                || contents.identity.as_ref().is_some_and(|id| id.did == did);
            contents.zeroize();
            if holds_account {
                Ok(())
            } else {
                Err(DesktopError::Unauthorized(
                    "re-authentication failed: the account is missing from the keyring".into(),
                ))
            }
        })
        .await
        .map_err(|e| DesktopError::Internal(format!("re-authentication task failed: {e}")))?
    }

    fn available_protectors(&self) -> Vec<ProtectorKind> {
        host_available_protectors()
    }

    async fn unlock(
        &self,
        input: &UnlockInput,
        profile_did: Option<&str>,
    ) -> Result<UnlockedSession> {
        let store = AgentKeyringStore::new(self.keyring_path());
        if store.sealed_scheme()?.is_none() {
            return Err(DesktopError::NotFound(format!(
                "no keyring found at {}",
                store.path().display()
            )));
        }
        let protector = protector_for_input(input)?;
        let store_clone = store.clone();
        let prot_clone = Arc::clone(&protector);
        let target_did = profile_did.map(str::to_owned);
        let contents = tokio::task::spawn_blocking(move || -> Result<KeyringContents> {
            let mut contents = store_clone.load(prot_clone.as_ref())?;
            if let Some(did) = target_did {
                contents.switch_profile(&did)?;
            }
            contents.sync_active_profile();
            Ok(contents)
        })
        .await
        .map_err(|e| DesktopError::Internal(format!("unlock task failed: {e}")))??;

        contents.state.require_active()?;
        let identity = contents
            .identity
            .clone()
            .ok_or_else(|| DesktopError::InvalidInput("keyring has no active identity".into()))?;
        let session_cfg = contents
            .session
            .clone()
            .ok_or_else(|| DesktopError::InvalidInput("keyring has no PDS session".into()))?;

        let db_path = self.db_path();
        let active_did = identity.did.clone();
        let engine = build_live_engine(
            identity,
            &session_cfg,
            &contents.db_key,
            &db_path,
            store.clone(),
            Arc::clone(&protector),
        )
        .await?;

        let mut engines = BTreeMap::new();
        engines.insert(active_did, engine);

        let now_mono = Duration::ZERO;
        let now_wall = SystemTime::now();
        Ok(UnlockedSession {
            contents: ZeroizingKeyringWrapper(contents),
            engines,
            protector: Some(protector),
            keyring_store: Some(store),
            account_keys: BTreeMap::new(),
            staged_imports: BTreeMap::new(),
            cached_dismissals: BTreeSet::new(),
            live_db_path: Some(db_path),
            idle_ttl: DESKTOP_DEFAULT_IDLE_TTL,
            last_activity_mono: now_mono,
            last_activity_wall: now_wall,
            last_tick_mono: now_mono,
            last_tick_wall: now_wall,
        })
    }

    async fn start_oauth_sign_in(
        &self,
        handle: &str,
        plc_url: Option<&str>,
        pds_url: Option<&str>,
    ) -> Result<PendingSignInHandle> {
        let trimmed = handle.trim().trim_start_matches('@').to_owned();
        if trimmed.is_empty() {
            return Err(DesktopError::InvalidInput(
                "enter an ATProto handle or DID".into(),
            ));
        }
        let plc = plc_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_PLC)
            .to_owned();
        let pds_override = pds_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let insecure_xrpc = allow_insecure_xrpc(pds_override.as_deref());
        let insecure_plc = allow_insecure_plc(&plc);
        let xrpc = Xrpc::new().with_insecure_local(insecure_xrpc);
        let resolver = Arc::new(
            PlcResolver::new(&plc)
                .with_insecure_plc(insecure_plc)
                .with_insecure_local(insecure_xrpc),
        );
        let did = resolve_identity(&xrpc, resolver.as_ref(), pds_override.as_deref(), &trimmed)
            .await
            .map_err(|e| DesktopError::InvalidInput(format!("resolving {trimmed}: {e}")))?;
        let resolved_pds = match &pds_override {
            Some(p) => p.clone(),
            None => resolver
                .pds_endpoint(&did)
                .await
                .map_err(|e| DesktopError::Internal(format!("resolving PDS for {did}: {e}")))?,
        };
        if !allow_insecure_xrpc(Some(&resolved_pds)) && is_loopback_http(&resolved_pds) {
            return Err(DesktopError::Unauthorized(
                "refusing http:// loopback PDS outside devnet mode".into(),
            ));
        }
        dern_atproto::checked_base_url("pds", &resolved_pds, insecure_xrpc)
            .map_err(|e| DesktopError::Unauthorized(format!("invalid PDS {resolved_pds}: {e}")))?;
        let loopback = Loopback::bind()
            .map_err(|e| DesktopError::Internal(format!("binding OAuth loopback listener: {e}")))?;
        let hint = (!trimmed.starts_with("did:")).then_some(trimmed.as_str());
        let auth = oauth::authorize(
            &xrpc,
            resolver.as_ref(),
            &did,
            hint,
            loopback.redirect_uri(),
        )
        .await
        .map_err(|e| DesktopError::Internal(format!("starting OAuth sign-in: {e}")))?;

        let auth_url = auth.url().to_owned();
        let expected_state = Zeroizing::new(auth.state().to_owned());
        let loopback_port = loopback.port();
        let dto = SignInSessionDto {
            session_id: format!("signin-{}", hex(&random::<8>())),
            handle: trimmed.clone(),
            did: Some(did.clone()),
            pds: Some(resolved_pds),
            auth_url: Some(auth_url.clone()),
            state: "awaitingCallback".to_owned(),
            account_exists: None,
            root_fingerprint: None,
            active_device_count: None,
            error: None,
        };
        let state = Arc::new(std::sync::Mutex::new(dto));
        let authenticated = Arc::new(Mutex::new(None));
        let (manual_tx, manual_rx) = oneshot::channel::<String>();
        let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
        let cb_rx = bridge_manual_callback(manual_rx, cancel_rx);

        let _ = open_browser_url(&auth_url);
        spawn_oauth_completion_task(
            xrpc,
            resolver,
            auth,
            loopback,
            (*expected_state).clone(),
            cb_rx,
            trimmed,
            did,
            plc,
            Arc::clone(&state),
            Arc::clone(&authenticated),
        );

        Ok(PendingSignInHandle {
            state,
            authenticated,
            manual_tx: Arc::new(std::sync::Mutex::new(Some(manual_tx))),
            cancel_tx: Arc::new(std::sync::Mutex::new(Some(cancel_tx))),
            loopback_port: Some(loopback_port),
            expected_oauth_state: Some(expected_state),
        })
    }

    async fn complete_onboarding_init(
        &self,
        auth: &AuthenticatedSignIn,
        input: &OnboardingInitInput,
    ) -> Result<(UnlockedSession, String)> {
        cert::validate_device_name(&input.device_name)?;
        self.verify_onboarding_passphrase(&input.keyring_passphrase)?;
        let protector: Arc<AnyAgentProtector> = Arc::new(AnyAgentProtector::Passphrase(
            PassphraseProtector::new(input.keyring_passphrase.clone())?,
        ));
        let (store, contents, is_first) = self.load_or_init_keyring(Arc::clone(&protector)).await?;
        if contents
            .profile(&auth.did)
            .is_some_and(|p| p.identity.is_some())
        {
            return Err(DesktopError::InvalidInput(
                "this account is already set up on this device".into(),
            ));
        }
        let net = auth
            .network
            .as_ref()
            .ok_or_else(|| DesktopError::InvalidInput("sign-in session has no network".into()))?
            .clone();
        let net_handle = net.clone();
        let trust = TursoTrustStore::open(&self.db_path(), &contents.db_key).await?;
        Engine::<AtprotoNetwork, TursoTrustStore, SystemClock>::ensure_new_account(&net).await?;
        let factor = dern_ctap::enrol(&auth.did)
            .map_err(|_| DesktopError::Unauthorized("Hardware key registration failed".into()))?;
        let engine = Engine::init_with_passkeys(
            net,
            trust,
            SystemClock,
            dern_core::recovery_prf::RP_ID,
            &[factor],
            &input.device_name,
        )
        .await?;
        let engine = engine.with_evaluator(Arc::new(CueEvaluator));
        install_personal_core_types(&engine, &auth.did).await?;
        let anchor = engine.trust_anchor().await?.to_string();

        let me = engine.identity().clone();
        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: me.did.clone(),
                device: me.device.id(),
            })?
            .0;
        let mut latest_session = auth.session_config.clone();
        if let Some(g) = net_handle.session().oauth_grant().await {
            latest_session.oauth = Some(from_oauth_grant(&g));
        }
        drop(engine);

        let session = self
            .persist_and_build_session(
                store,
                protector,
                contents,
                is_first,
                me,
                next_state,
                latest_session,
            )
            .await?;
        Ok((session, anchor))
    }

    async fn complete_onboarding_recover(
        &self,
        auth: &AuthenticatedSignIn,
        input: &OnboardingRecoverInput,
    ) -> Result<(UnlockedSession, Vec<String>)> {
        cert::validate_device_name(&input.device_name)?;
        self.verify_onboarding_passphrase(&input.keyring_passphrase)?;
        let protector: Arc<AnyAgentProtector> = Arc::new(AnyAgentProtector::Passphrase(
            PassphraseProtector::new(input.keyring_passphrase.clone())?,
        ));
        let (store, contents, is_first) = self.load_or_init_keyring(Arc::clone(&protector)).await?;
        if contents
            .profile(&auth.did)
            .is_some_and(|p| p.identity.is_some())
        {
            return Err(DesktopError::InvalidInput(
                "this account is already set up on this device".into(),
            ));
        }

        let net = auth
            .network
            .as_ref()
            .ok_or_else(|| DesktopError::InvalidInput("sign-in session has no network".into()))?
            .clone();
        let net_handle = net.clone();
        let trust = TursoTrustStore::open(&self.db_path(), &contents.db_key).await?;
        let key = dern_ctap::existing(&auth.did)
            .map_err(|_| DesktopError::Unauthorized("Hardware key verification failed".into()))?;
        let signed = key.signed.clone();
        let (engine, failed) = Engine::recover_with_passkey(
            net,
            trust,
            SystemClock,
            key.proof(&signed),
            &input.device_name,
            None,
        )
        .await?;

        let me = engine.identity().clone();
        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: me.did.clone(),
                device: me.device.id(),
            })?
            .0;
        let mut latest_session = auth.session_config.clone();
        if let Some(g) = net_handle.session().oauth_grant().await {
            latest_session.oauth = Some(from_oauth_grant(&g));
        }
        drop(engine);

        let failed_msgs = failed
            .into_iter()
            .map(|(v, err)| format!("{}: {err}", v.skey()))
            .collect();
        let session = self
            .persist_and_build_session(
                store,
                protector,
                contents,
                is_first,
                me,
                next_state,
                latest_session,
            )
            .await?;
        Ok((session, failed_msgs))
    }

    fn verify_onboarding_passphrase(&self, keyring_passphrase: &str) -> Result<()> {
        if keyring_passphrase.chars().count() < 8 {
            return Err(DesktopError::InvalidInput(
                "keyring passphrase must be at least 8 characters".into(),
            ));
        }
        let store = AgentKeyringStore::new(self.keyring_path());
        if store.sealed_scheme()?.is_some() {
            let protector = PassphraseProtector::new(keyring_passphrase.to_owned())?;
            let _ = store.load(&protector)?;
        }
        Ok(())
    }

    async fn open_onboarding_pairing_channel(
        &self,
        auth: &AuthenticatedSignIn,
        secret: &dern_core::pairing::PairingSecret,
    ) -> Result<MailboxChannel<'static>> {
        let net = auth
            .network
            .as_ref()
            .ok_or_else(|| DesktopError::InvalidInput("sign-in session has no network".into()))?
            .clone();
        let mailbox: Arc<dyn PairingMailbox> = Arc::new(net);
        Ok(MailboxChannel::open_shared(mailbox, secret, PairingRole::Joiner).await?)
    }

    async fn finish_onboarding_pairing(
        &self,
        auth: &AuthenticatedSignIn,
        keyring_passphrase: Zeroizing<String>,
        identity: LocalIdentity,
        root: RootRecord,
    ) -> Result<UnlockedSession> {
        if identity.did != auth.did {
            return Err(DesktopError::Unauthorized(format!(
                "pairing sponsor is {} but signed in as {}",
                identity.did, auth.did
            )));
        }
        let protector: Arc<AnyAgentProtector> = Arc::new(AnyAgentProtector::Passphrase(
            PassphraseProtector::new((*keyring_passphrase).clone())?,
        ));
        let (store, contents, is_first) = self.load_or_init_keyring(Arc::clone(&protector)).await?;
        if contents
            .profile(&auth.did)
            .is_some_and(|p| p.identity.is_some())
        {
            return Err(DesktopError::InvalidInput(
                "this account is already set up on this device".into(),
            ));
        }

        let trust = TursoTrustStore::open(&self.db_path(), &contents.db_key).await?;
        trust
            .pin_root(&identity.did, &VerifyingKey::from_bytes(&root.root_key)?)
            .await?;
        drop(trust);

        let next_state = DeviceState::Fresh
            .handle(DeviceEvent::BeginPairing)?
            .0
            .handle(DeviceEvent::Paired {
                did: identity.did.clone(),
                device: identity.device.id(),
            })?
            .0;
        let mut latest_session = auth.session_config.clone();
        if let Some(net) = &auth.network
            && let Some(g) = net.session().oauth_grant().await
        {
            latest_session.oauth = Some(from_oauth_grant(&g));
        }

        self.persist_and_build_session(
            store,
            protector,
            contents,
            is_first,
            identity,
            next_state,
            latest_session,
        )
        .await
    }
}

/// Active QR pairing driver handle held in [`DesktopBackend`].
struct ActivePairingHandle {
    state: Arc<std::sync::Mutex<PairingSessionDto>>,
    approval_tx: Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>,
    /// Set by a lock: the driver stops at its next step.
    cancelled: watch::Sender<bool>,
}

impl ActivePairingHandle {
    fn new(
        state: &Arc<std::sync::Mutex<PairingSessionDto>>,
        approval_tx: &Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>,
    ) -> (Self, watch::Receiver<bool>) {
        let (cancelled, cancelled_rx) = watch::channel(false);
        (
            Self {
                state: Arc::clone(state),
                approval_tx: Arc::clone(approval_tx),
                cancelled,
            },
            cancelled_rx,
        )
    }

    /// Cancels the pairing: denies a pending approval, stops the driver and
    /// drops the ticket, so nothing pairs on a locked desktop.
    fn cancel(&self) {
        let _ = self.cancelled.send(true);
        if let Some(tx) = self.approval_tx.lock().expect("lock").take() {
            let _ = tx.send(false);
        }
        let mut st = self.state.lock().expect("lock");
        if st.state != "Done" && st.state != "Failed" {
            PAIRING_CANCELLED_STATE.clone_into(&mut st.state);
            st.error = Some("cancelled because the desktop locked".to_owned());
        }
        st.ticket = None;
        st.qr = None;
    }
}

/// The state a pairing session is left in when a lock cancels it.
const PAIRING_CANCELLED_STATE: &str = "Cancelled";

/// Runs `drive` until it finishes or the pairing is cancelled. `None`
/// means cancelled, and the caller leaves the cancelled state alone.
async fn unless_cancelled<T>(
    drive: impl std::future::Future<Output = T>,
    mut cancelled: watch::Receiver<bool>,
) -> Option<T> {
    if *cancelled.borrow() {
        return None;
    }
    let observer = cancelled.clone();
    tokio::select! {
        result = drive => {
            if *observer.borrow() { None } else { Some(result) }
        }
        _ = cancelled.wait_for(|cancelled| *cancelled) => None,
    }
}

async fn wait_for_cancellation(cancelled: &mut watch::Receiver<bool>) {
    let _ = cancelled.wait_for(|c| *c).await;
}

async fn unless_cancelled_before_commit<T>(
    drive: impl std::future::Future<Output = T>,
    mut cancelled: watch::Receiver<bool>,
    commit_started: &AtomicBool,
) -> Option<T> {
    if *cancelled.borrow() {
        return None;
    }
    let observer = cancelled.clone();
    tokio::pin!(drive);
    tokio::select! {
        result = &mut drive => {
            if *observer.borrow() && !commit_started.load(AtomicOrdering::SeqCst) {
                None
            } else {
                Some(result)
            }
        }
        () = wait_for_cancellation(&mut cancelled) => {
            if commit_started.load(AtomicOrdering::SeqCst) {
                Some(drive.await)
            } else {
                None
            }
        }
    }
}

struct DesktopSponsorHooks {
    engine: Arc<dyn EnginePort>,
    state: Arc<std::sync::Mutex<PairingSessionDto>>,
    approval_tx: Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>,
    /// The desktop session and generation, checked before & after approval and
    /// before device/vault-key publication so a lock stops enrollment.
    session: Arc<Mutex<Option<UnlockedSession>>>,
    generation: Arc<Generation>,
    guard: Guard,
    cancelled: watch::Receiver<bool>,
}

impl DesktopSponsorHooks {
    async fn ensure_active(&self) -> dern_core::Result<()> {
        if *self.cancelled.borrow()
            || !self.generation.still_valid(self.guard)
            || self.session.lock().await.is_none()
        {
            return Err(dern_core::Error::port("pairing", DesktopError::Locked));
        }
        Ok(())
    }
}

#[async_trait]
impl SponsorHooks for DesktopSponsorHooks {
    async fn approve(&self, device: &PendingDevice) -> bool {
        if self.ensure_active().await.is_err() {
            return false;
        }
        let (tx, rx) = oneshot::channel();
        {
            *self.approval_tx.lock().expect("lock") = Some(tx);
            let mut st = self.state.lock().expect("lock");
            "AwaitingApproval".clone_into(&mut st.state);
            st.sas_code = Some(device.sas.clone());
            st.peer_device_name = Some(device.name.clone());
            st.peer_device_kind = Some(device.kind.as_str().to_owned());
            st.peer_device_id = Some(device.public.id.0.clone());
        }
        rx.await.unwrap_or(false) && self.ensure_active().await.is_ok()
    }

    async fn publish_device(&self, cert: &DeviceRecord) -> dern_core::Result<()> {
        self.ensure_active().await?;
        self.engine
            .publish_device(cert)
            .await
            .map_err(|e| dern_core::Error::port("pairing", e))
    }

    async fn wrap_vault_keys(&self, device: &DevicePublic) -> dern_core::Result<()> {
        self.ensure_active().await?;
        self.engine
            .wrap_for_new_device(device)
            .await
            .map(|_| ())
            .map_err(|e| dern_core::Error::port("pairing", e))
    }
}

enum JoinerPersistTarget {
    Unlocked {
        factory: Arc<dyn DesktopFactory>,
        session: Arc<Mutex<Option<UnlockedSession>>>,
        device_name: String,
        generation: Arc<Generation>,
        guard: Guard,
    },
    Onboarding {
        auth: Box<AuthenticatedSignIn>,
        passphrase: Zeroizing<String>,
        factory: Arc<dyn DesktopFactory>,
        session_out: Arc<Mutex<Option<UnlockedSession>>>,
        generation: Arc<Generation>,
        guard: Guard,
    },
}

struct DesktopJoinerHooks {
    state: Arc<std::sync::Mutex<PairingSessionDto>>,
    approval_tx: Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>,
    cancelled: watch::Receiver<bool>,
    commit_started: Arc<AtomicBool>,
    persist: JoinerPersistTarget,
}

impl DesktopJoinerHooks {
    async fn persist_unlocked_live(
        session: &Mutex<Option<UnlockedSession>>,
        identity: &LocalIdentity,
        root: &RootRecord,
        device_name: &str,
    ) -> Result<bool> {
        let (db_path, db_key, store, protector, mut contents) = {
            let guard = session.lock().await;
            let Some(s) = guard.as_ref() else {
                return Err(DesktopError::Locked);
            };
            let (Some(db), Some(st), Some(prot)) = (
                s.live_db_path.clone(),
                s.keyring_store.clone(),
                s.protector.clone(),
            ) else {
                return Ok(false);
            };
            (
                db,
                s.contents.0.db_key.clone(),
                st,
                prot,
                s.contents.0.clone(),
            )
        };
        let trust = TursoTrustStore::open(&db_path, &db_key).await?;
        trust
            .pin_root(&identity.did, &VerifyingKey::from_bytes(&root.root_key)?)
            .await?;
        drop(trust);

        let (state, _) = DeviceState::Fresh
            .handle(DeviceEvent::BeginPairing)?
            .0
            .handle(DeviceEvent::Paired {
                did: identity.did.clone(),
                device: identity.device.id(),
            })?;
        let profile_label = if device_name.trim().is_empty() {
            identity.name.clone()
        } else {
            device_name.to_owned()
        };
        contents.add_profile(AccountProfile::new(
            profile_label,
            identity.did.clone(),
            Some(identity.clone()),
            state,
            None,
        ))?;
        let contents_save = contents.clone();
        tokio::task::spawn_blocking(move || store.save(protector.as_ref(), &contents_save))
            .await
            .map_err(|e| DesktopError::Internal(format!("keyring save task failed: {e}")))??;

        let mut guard = session.lock().await;
        if let Some(s) = guard.as_mut() {
            s.contents = ZeroizingKeyringWrapper(contents);
        }
        Ok(true)
    }
}

#[async_trait]
impl JoinerHooks for DesktopJoinerHooks {
    async fn approve(&self, sas: &str) -> bool {
        if *self.cancelled.borrow() {
            return false;
        }
        let (tx, rx) = oneshot::channel();
        {
            *self.approval_tx.lock().expect("lock") = Some(tx);
            let mut st = self.state.lock().expect("lock");
            "AwaitingApproval".clone_into(&mut st.state);
            st.sas_code = Some(sas.to_owned());
        }
        let approved = rx.await.unwrap_or(false);
        approved && !*self.cancelled.borrow()
    }

    async fn store_identity(
        &self,
        identity: &LocalIdentity,
        root: &RootRecord,
    ) -> dern_core::Result<()> {
        if *self.cancelled.borrow() {
            return Err(dern_core::Error::port("pairing", DesktopError::Locked));
        }
        self.commit_started.store(true, AtomicOrdering::SeqCst);
        match &self.persist {
            JoinerPersistTarget::Unlocked {
                factory,
                session,
                device_name,
                generation,
                guard,
            } => {
                if !generation.still_valid(*guard) || session.lock().await.is_none() {
                    return Err(dern_core::Error::port("pairing", DesktopError::Locked));
                }
                let persisted_live =
                    Self::persist_unlocked_live(session, identity, root, device_name)
                        .await
                        .map_err(|e| dern_core::Error::port("pairing", e))?;
                if !persisted_live {
                    factory
                        .join_enroll(identity, root, device_name)
                        .await
                        .map_err(|e| dern_core::Error::port("pairing", e))?;
                }
                Ok(())
            }
            JoinerPersistTarget::Onboarding {
                auth,
                passphrase,
                factory,
                session_out,
                generation,
                guard,
            } => {
                if !generation.still_valid(*guard) {
                    return Err(dern_core::Error::port("pairing", DesktopError::Locked));
                }
                let unlocked = factory
                    .finish_onboarding_pairing(
                        auth,
                        (*passphrase).clone(),
                        identity.clone(),
                        root.clone(),
                    )
                    .await
                    .map_err(|e| dern_core::Error::port("pairing", e))?;
                *session_out.lock().await = Some(unlocked);
                Ok(())
            }
        }
    }
}

type LockHook = Arc<dyn Fn(LockReasonDto) + Send + Sync>;

/// A hook run just before a secret or an unlock is released, so a test can
/// lock in the middle of the work.
#[cfg(feature = "test-support")]
pub type ReleaseHook = Arc<dyn Fn() + Send + Sync>;

/// The background work that keeps a desktop session's deadlines while no
/// command arrives: the session timer and the OS lock watcher. Dropping it,
/// or calling [`SessionTasks::stop`], stops both.
pub struct SessionTasks {
    shutdown: watch::Sender<bool>,
    handles: Vec<JoinHandle<()>>,
}

impl SessionTasks {
    /// Stops the timer and the watcher.
    pub fn stop(&self) {
        let _ = self.shutdown.send(true);
        for handle in &self.handles {
            handle.abort();
        }
    }
}

impl Drop for SessionTasks {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Core stateful backend driving all Desktop UI commands and tests.
pub struct DesktopBackend {
    home: PathBuf,
    factory: Arc<dyn DesktopFactory>,
    clock: Arc<dyn ClockSource>,
    clipboard: Arc<DesktopClipboard>,
    approvals: Arc<ApprovalCoordinator>,
    session: Arc<Mutex<Option<UnlockedSession>>>,
    /// The session deadlines, decided by `dern-session`. Taken after
    /// `session`, never before it.
    policy: Arc<std::sync::Mutex<SessionState>>,
    /// Bumped by every lock, under the session mutex: work that started
    /// before a lock cannot release a secret or install an unlock after it.
    generation: Arc<Generation>,
    /// The wrong-secret limiter, kept for the backend's life so deleting
    /// its file does not reset the count.
    unlock_attempts: UnlockAttempts,
    /// Runs unlocks one at a time, so guesses sent in parallel are counted
    /// one by one.
    unlock_gate: Mutex<()>,
    last_lock_reason: Arc<Mutex<Option<LockReasonDto>>>,
    lock_trigger: LockTrigger,
    last_trigger_seq: Mutex<u64>,
    evaluator: Arc<CueEvaluator>,
    pulled_configs: Mutex<BTreeMap<String, (u64, ConfigModule)>>,
    pairing_sessions: Mutex<BTreeMap<String, ActivePairingHandle>>,
    sign_in_sessions: Arc<Mutex<BTreeMap<String, PendingSignInHandle>>>,
    nmh_pairings: Mutex<BTreeMap<String, bool>>,
    breach_checker: Option<Arc<dyn BreachChecker>>,
    /// Prompts the hardware security key for root-authorised operations.
    hardware_key: Arc<dyn HardwareKeyVerifier>,
    idle_ttl: Duration,
    on_lock: std::sync::Mutex<Option<LockHook>>,
    #[cfg(feature = "test-support")]
    release_hook: std::sync::Mutex<Option<ReleaseHook>>,
}

impl DesktopBackend {
    /// Creates a production [`DesktopBackend`] rooted at `home`.
    #[must_use]
    pub fn new(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let factory = Arc::new(LiveDesktopFactory::new(&home));
        let clock: Arc<dyn ClockSource> = Arc::new(BootClockSource::default());
        let clipboard = Arc::new(DesktopClipboard::system(Arc::clone(&clock)));
        Self::with_components(
            home,
            factory,
            clock,
            clipboard,
            Arc::new(ApprovalCoordinator::new()),
            DESKTOP_DEFAULT_IDLE_TTL,
        )
    }

    /// Creates a [`DesktopBackend`] with injectable factory, clock, clipboard,
    /// and approval coordinator (for headless unit and integration tests).
    #[must_use]
    pub fn with_components(
        home: impl Into<PathBuf>,
        factory: Arc<dyn DesktopFactory>,
        clock: Arc<dyn ClockSource>,
        clipboard: Arc<DesktopClipboard>,
        approvals: Arc<ApprovalCoordinator>,
        idle_ttl: Duration,
    ) -> Self {
        let home = home.into();
        Self {
            unlock_attempts: UnlockAttempts::new(FileAttemptStore::in_home(&home)),
            unlock_gate: Mutex::new(()),
            home,
            factory,
            clock,
            clipboard,
            approvals,
            session: Arc::new(Mutex::new(None)),
            policy: Arc::new(std::sync::Mutex::new(SessionState::new(
                SessionPolicy::new(idle_ttl.as_secs(), DEFAULT_BACKGROUND_GRACE_SECS),
            ))),
            generation: Arc::new(Generation::new()),
            last_lock_reason: Arc::new(Mutex::new(None)),
            lock_trigger: LockTrigger::new(),
            last_trigger_seq: Mutex::new(0),
            evaluator: Arc::new(CueEvaluator),
            pulled_configs: Mutex::new(BTreeMap::new()),
            pairing_sessions: Mutex::new(BTreeMap::new()),
            sign_in_sessions: Arc::new(Mutex::new(BTreeMap::new())),
            nmh_pairings: Mutex::new(BTreeMap::new()),
            breach_checker: None,
            hardware_key: Arc::new(CtapHardwareKeyVerifier),
            idle_ttl,
            on_lock: std::sync::Mutex::new(None),
            #[cfg(feature = "test-support")]
            release_hook: std::sync::Mutex::new(None),
        }
    }

    /// Sets the hook run just before a secret or an unlock is released.
    #[cfg(feature = "test-support")]
    pub fn set_release_hook(&self, hook: Option<ReleaseHook>) {
        *self
            .release_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = hook;
    }

    /// Runs the test hook, then applies any lock trigger raised while the
    /// work ran, so it counts before anything is released.
    async fn before_release(&self) {
        #[cfg(feature = "test-support")]
        {
            let hook = self
                .release_hook
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        let _ = self.check_auto_lock().await;
    }

    /// Releases `value`, a secret read under `guard`, only if no lock ran
    /// since. A refused value is dropped here, so a zeroizing one is wiped.
    async fn release<T>(&self, guard: Guard, value: T) -> Result<T> {
        self.before_release().await;
        let session = self.session.lock().await;
        if session.is_none() {
            drop(value);
            return Err(DesktopError::Locked);
        }
        self.generation
            .check(guard, value)
            .map_err(|_| DesktopError::Locked)
    }

    /// Copies `value`, read under `guard`, only if no lock ran since. The
    /// session mutex is held across the check and the write, so a lock
    /// either comes first and refuses it, or comes after and wipes it.
    async fn copy_guarded(
        &self,
        guard: Guard,
        kind: ClipboardKind,
        value: &[u8],
    ) -> Result<ClipboardStatusDto> {
        self.before_release().await;
        let session = self.session.lock().await;
        if session.is_none() || !self.generation.still_valid(guard) {
            return Err(DesktopError::Locked);
        }
        let status = self.clipboard.copy(kind, value);
        drop(session);
        status
    }

    /// Writes `bytes`, read under `guard`, to a new private file only if no
    /// lock ran since, holding the session mutex across both.
    async fn write_guarded(
        &self,
        guard: Guard,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf> {
        self.before_release().await;
        let session = self.session.lock().await;
        if session.is_none() || !self.generation.still_valid(guard) {
            return Err(DesktopError::Locked);
        }
        let written = write_new_private_file(directory, file_name, bytes);
        drop(session);
        written
    }

    /// Attaches a custom [`BreachChecker`] used when `check_breaches == true`
    /// (for deterministic Watchtower k-Anonymity tests).
    #[must_use]
    pub fn with_breach_checker(mut self, checker: Arc<dyn BreachChecker>) -> Self {
        self.breach_checker = Some(checker);
        self
    }

    /// Replaces the [`HardwareKeyVerifier`] that root-authorised operations
    /// and hardware-key re-authentication prompt (for tests that stand in
    /// for `dern-ctap`).
    #[must_use]
    pub fn with_hardware_key_verifier(mut self, verifier: Arc<dyn HardwareKeyVerifier>) -> Self {
        self.hardware_key = verifier;
        self
    }

    /// Registers a callback invoked when the session auto-locks or locks.
    pub fn set_lock_notifier(&self, hook: Arc<dyn Fn(LockReasonDto) + Send + Sync>) {
        *self.on_lock.lock().expect("lock") = Some(hook);
    }

    /// Access to the [`ApprovalCoordinator`] (`dern_agent::ApprovalHandler`).
    #[must_use]
    pub fn approvals(&self) -> Arc<ApprovalCoordinator> {
        Arc::clone(&self.approvals)
    }

    /// Access to [`LockTrigger`] for OS sleep/screen-lock watchers.
    #[must_use]
    pub fn lock_trigger(&self) -> LockTrigger {
        self.lock_trigger.clone()
    }

    /// Starts the session timer and the platform's OS lock watcher on the
    /// current Tokio runtime. Without them a session locks only when the
    /// next command arrives; with them it locks at its deadline, on an OS
    /// lock and before sleep, whether or not the UI calls in.
    #[must_use]
    pub fn start_session_tasks(self: &Arc<Self>) -> SessionTasks {
        self.start_session_tasks_with(Arc::new(DefaultOsLockWatcher), SESSION_TICK)
    }

    /// [`Self::start_session_tasks`] with an injected watcher and tick, for
    /// tests and for hosts with their own OS integration.
    #[must_use]
    pub fn start_session_tasks_with(
        self: &Arc<Self>,
        watcher: Arc<dyn OsLockWatcher>,
        tick: Duration,
    ) -> SessionTasks {
        let (shutdown, shutdown_rx) = watch::channel(false);
        let trigger = self.lock_trigger();
        let watcher_shutdown = shutdown_rx.clone();
        let watcher_task = tokio::spawn(async move {
            watcher.watch(trigger, watcher_shutdown).await;
        });
        let backend = Arc::downgrade(self);
        let mut triggers = self.lock_trigger.subscribe();
        let mut stopping = shutdown_rx;
        let timer_task = tokio::spawn(async move {
            let mut interval = tokio::time::interval(tick);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                tokio::select! {
                    _ = interval.tick() => {}
                    changed = triggers.changed() => {
                        if changed.is_err() {
                            break;
                        }
                    }
                    changed = stopping.changed() => {
                        if changed.is_err() || *stopping.borrow() {
                            break;
                        }
                    }
                }
                let Some(backend) = backend.upgrade() else {
                    break;
                };
                backend.tick().await;
            }
        });
        SessionTasks {
            shutdown,
            handles: vec![watcher_task, timer_task],
        }
    }

    /// One tick of the session timer: the deadlines, the OS lock triggers
    /// and the clipboard's timed wipe.
    async fn tick(&self) {
        let _ = self.check_auto_lock().await;
        let _ = self.clipboard.expire();
    }

    /// Locks for good as the app quits: zeroises the session and wipes the
    /// clipboard, whether or not a session was unlocked.
    pub async fn quit(&self) -> Result<DesktopStatusDto> {
        let _ = self.policy_state().quit();
        self.lock_now(LockReasonDto::Shutdown).await
    }

    fn policy_state(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.policy
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Checks the session deadlines and the OS lock triggers, and locks when
    /// one has passed or fired.
    pub async fn check_auto_lock(&self) -> Option<LockReasonDto> {
        let mut guard = self.session.lock().await;
        let (trig_seq, trig_reason) = {
            let rx = self.lock_trigger.subscribe();
            *rx.borrow()
        };
        let mut last_seq = self.last_trigger_seq.lock().await;
        if trig_seq != *last_seq {
            *last_seq = trig_seq;
            drop(last_seq);
            let reason = trig_reason.unwrap_or(LockReason::OsScreenLock);
            // An OS lock or sleep locks whatever the settings (S2).
            let _ = match reason {
                LockReason::OsSleep | LockReason::SleepJump => self.policy_state().system_sleep(),
                _ => self.policy_state().os_locked(),
            };
            let r = LockReasonDto::from(reason);
            self.clear_session(&mut guard, r).await;
            self.notify_lock(r);
            return Some(r);
        }
        drop(last_seq);

        let now = moment(&*self.clock);
        let now_mono = self.clock.now_mono();
        let now_wall = self.clock.now_wall();
        let reason = if let Some(rt) = guard.as_mut() {
            let wall_idle = now_wall
                .duration_since(rt.last_activity_wall)
                .unwrap_or(Duration::ZERO);
            let tick_mono = now_mono.saturating_sub(rt.last_tick_mono);
            let tick_wall = now_wall
                .duration_since(rt.last_tick_wall)
                .unwrap_or(Duration::ZERO);
            let sleep_jump = tick_wall.saturating_sub(tick_mono);
            let decision = self.policy_state().poll(now);

            if sleep_jump > rt.idle_ttl {
                Some(LockReasonDto::SleepJump)
            } else if let Decision::LockNow(reason) = decision {
                Some(LockReasonDto::from(reason))
            } else if wall_idle >= rt.idle_ttl {
                // The boot clock decides; the wall clock can only lock
                // sooner, for a platform whose monotonic clock stops in
                // sleep.
                Some(LockReasonDto::IdleTimeout)
            } else {
                rt.last_tick_mono = now_mono;
                rt.last_tick_wall = now_wall;
                None
            }
        } else {
            None
        };
        if let Some(r) = reason {
            self.clear_session(&mut guard, r).await;
            self.notify_lock(r);
        }
        reason
    }

    fn notify_lock(&self, reason: LockReasonDto) {
        if let Some(cb) = self.on_lock.lock().expect("lock").as_ref() {
            cb(reason);
        }
    }

    /// Locks: zeroises the unlocked session and wipes the clipboard. The
    /// caller holds the session mutex, so nothing unlocks in between.
    async fn clear_session(
        &self,
        session_guard: &mut Option<UnlockedSession>,
        reason: LockReasonDto,
    ) {
        self.generation.bump();
        self.policy_state().locked();
        if let Some(mut old) = session_guard.take() {
            old.zeroize_all();
        }
        *self.last_lock_reason.lock().await = Some(reason);
        let _ = self.clipboard.wipe_now();
        self.pulled_configs.lock().await.clear();
        self.cancel_pending_flows().await;
    }

    /// Cancels every sign-in and pairing in progress, so none finishes on a
    /// locked desktop: a sign-in's grant is dropped, a pairing prompt is
    /// denied and its ticket forgotten.
    async fn cancel_pending_flows(&self) {
        {
            let mut sign_ins = self.sign_in_sessions.lock().await;
            for handle in sign_ins.values_mut() {
                let cancelled = handle.cancelled_from();
                // The sign-in's grant goes, even where a task still holds
                // the old slot.
                drop(handle.authenticated.lock().await.take());
                *handle = cancelled;
            }
        }
        for handle in self.pairing_sessions.lock().await.values() {
            handle.cancel();
        }
        self.approvals.cancel_all_pending();
        self.nmh_pairings.lock().await.clear();
    }

    async fn touch_activity(&self) {
        let mut guard = self.session.lock().await;
        if let Some(rt) = guard.as_mut() {
            // Activity never moves a deadline that has already passed: the
            // policy refuses, and the next check locks.
            if let Decision::LockNow(_) = self.policy_state().activity(moment(&*self.clock)) {
                return;
            }
            let now_mono = self.clock.now_mono();
            let now_wall = self.clock.now_wall();
            rt.last_activity_mono = now_mono;
            rt.last_activity_wall = now_wall;
            rt.last_tick_mono = now_mono;
            rt.last_tick_wall = now_wall;
        }
    }

    /// Queries the current lock, account, protector, and pending prompt status.
    pub async fn status(&self) -> Result<DesktopStatusDto> {
        let _ = self.check_auto_lock().await;
        let (keyring_exists, sealed_scheme) = self.factory.keyring_info()?;
        let guard = self.session.lock().await;
        let last_lock_reason = *self.last_lock_reason.lock().await;
        let pending_auth_count = self.approvals.pending_count();
        let paired_nmh_sessions = self
            .nmh_pairings
            .lock()
            .await
            .values()
            .filter(|confirmed| **confirmed)
            .count();

        let (unlocked, active_did, active_label, profiles, idle_ttl_secs, idle_remaining_secs) =
            if let Some(rt) = guard.as_ref() {
                let profiles = profiles_from_contents(&rt.contents.0);
                let active_did = rt.contents.0.active_did.clone();
                let active_label = rt.contents.0.active_profile().map(|p| p.label.clone());
                let rem = self
                    .policy_state()
                    .idle_remaining_secs(moment(&*self.clock))
                    .unwrap_or(0);
                (
                    true,
                    active_did,
                    active_label,
                    profiles,
                    rt.idle_ttl.as_secs(),
                    Some(rem),
                )
            } else {
                (false, None, None, Vec::new(), self.idle_ttl.as_secs(), None)
            };

        Ok(DesktopStatusDto {
            unlocked,
            active_did,
            active_label,
            profile_count: profiles.len(),
            profiles,
            idle_ttl_secs,
            idle_remaining_secs,
            last_lock_reason,
            paired_nmh_sessions,
            available_protectors: self.factory.available_protectors(),
            clipboard_clear_secs: SENSITIVE_CLIPBOARD_TTL_SECS,
            pending_auth_count,
            socket_path: socket_path_for_home(&self.home).display().to_string(),
            keyring_exists,
            sealed_scheme,
        })
    }

    /// Installs `session`, unlocked under `guard`, unless a lock ran since:
    /// a lock that arrives during an unlock wins. A lock trigger raised
    /// while the keyring was opening (such as the machine going to sleep)
    /// is applied first.
    async fn activate_session(
        &self,
        guard: Guard,
        session: UnlockedSession,
        idle_ttl_secs: Option<u64>,
    ) -> Result<DesktopStatusDto> {
        self.before_release().await;
        activate_unlocked_session(
            &self.session,
            &self.policy,
            &self.generation,
            guard,
            &self.last_lock_reason,
            &self.clock,
            self.idle_ttl,
            session,
            idle_ttl_secs,
        )
        .await?;
        self.status().await
    }

    /// Unlocks the desktop session using passphrase or OS/hardware `KeyProtector`.
    pub async fn unlock(
        &self,
        input: UnlockInput,
        profile_did: Option<String>,
        idle_ttl_secs: Option<u64>,
    ) -> Result<DesktopStatusDto> {
        let _gate = self.unlock_gate.lock().await;
        let _ = self.check_auto_lock().await;
        // Every protector counts: a wrong FIDO2 PIN or a Secret Service key
        // that no longer opens the keyring waits like a wrong passphrase.
        let wait = self.unlock_attempts.wait_remaining(moment(&*self.clock));
        if wait > 0 {
            return Err(DesktopError::TooManyAttempts(wait));
        }
        let guard = self.generation.start();
        let session = match self.factory.unlock(&input, profile_did.as_deref()).await {
            Ok(session) => session,
            Err(error) => {
                if is_wrong_secret(&error) {
                    self.unlock_attempts.record_failure(moment(&*self.clock));
                }
                return Err(error);
            }
        };
        self.unlock_attempts.reset();
        self.activate_session(guard, session, idle_ttl_secs).await
    }

    /// Starts an interactive `ATProto` OAuth loopback sign-in flow.
    pub async fn start_oauth_sign_in(
        &self,
        handle: String,
        plc_url: Option<String>,
        pds_url: Option<String>,
    ) -> Result<SignInSessionDto> {
        let pending = self
            .factory
            .start_oauth_sign_in(&handle, plc_url.as_deref(), pds_url.as_deref())
            .await?;
        let dto = pending.state.lock().expect("lock").clone();
        self.sign_in_sessions
            .lock()
            .await
            .insert(dto.session_id.clone(), pending);
        Ok(dto)
    }

    /// Queries the current state of an OAuth loopback sign-in session.
    pub async fn sign_in_status(&self, session_id: &str) -> Result<SignInSessionDto> {
        let guard = self.sign_in_sessions.lock().await;
        let handle = guard
            .get(session_id)
            .ok_or_else(|| DesktopError::NotFound(format!("sign-in session {session_id}")))?;
        Ok(handle.state.lock().expect("lock").clone())
    }

    /// Submits a manually pasted OAuth callback redirect URL for `session_id`.
    pub async fn submit_oauth_callback(
        &self,
        session_id: &str,
        callback_url: String,
    ) -> Result<SignInSessionDto> {
        let guard = self.sign_in_sessions.lock().await;
        let handle = guard
            .get(session_id)
            .ok_or_else(|| DesktopError::NotFound(format!("sign-in session {session_id}")))?;
        let query = match (handle.loopback_port, &handle.expected_oauth_state) {
            (Some(port), Some(expected_state)) => {
                validate_manual_callback_url(&callback_url, port, expected_state.as_str())
                    .map_err(|e| DesktopError::InvalidInput(e.to_string()))?
            }
            _ => callback_url.trim().trim_start_matches('?').to_owned(),
        };
        if query.is_empty() {
            return Err(DesktopError::InvalidInput(
                "callback URL or query must not be empty".into(),
            ));
        }
        let tx = handle
            .manual_tx
            .lock()
            .expect("lock")
            .take()
            .ok_or_else(|| {
                DesktopError::InvalidInput("sign-in session is no longer awaiting callback".into())
            })?;
        let _ = tx.send(query);
        Ok(handle.state.lock().expect("lock").clone())
    }

    /// Cancels an in-flight OAuth loopback sign-in session.
    pub async fn cancel_oauth_sign_in(&self, session_id: &str) -> Result<SignInSessionDto> {
        let guard = self.sign_in_sessions.lock().await;
        let handle = guard
            .get(session_id)
            .ok_or_else(|| DesktopError::NotFound(format!("sign-in session {session_id}")))?;
        {
            let mut st = handle.state.lock().expect("lock");
            if st.state == "awaitingCallback" {
                "cancelled".clone_into(&mut st.state);
                st.auth_url = None;
            }
        }
        if let Some(tx) = handle.cancel_tx.lock().expect("lock").take() {
            let _ = tx.send(());
        }
        Ok(handle.state.lock().expect("lock").clone())
    }

    async fn authenticated_sign_in(&self, session_id: &str) -> Result<AuthenticatedSignIn> {
        let auth_slot = {
            let guard = self.sign_in_sessions.lock().await;
            let handle = guard
                .get(session_id)
                .ok_or_else(|| DesktopError::NotFound(format!("sign-in session {session_id}")))?;
            Arc::clone(&handle.authenticated)
        };
        let auth = auth_slot.lock().await.clone().ok_or_else(|| {
            DesktopError::InvalidInput("ATProto OAuth sign-in has not completed yet".into())
        })?;
        Ok(auth)
    }

    async fn check_onboarding_passphrase(&self, keyring_passphrase: &str) -> Result<()> {
        if keyring_passphrase.chars().count() < 8 {
            return Err(DesktopError::InvalidInput(
                "keyring passphrase must be at least 8 characters".into(),
            ));
        }
        let _gate = self.unlock_gate.lock().await;
        let wait = self.unlock_attempts.wait_remaining(moment(&*self.clock));
        if wait > 0 {
            return Err(DesktopError::TooManyAttempts(wait));
        }
        let has_existing = self.factory.keyring_info()?.0;
        let factory = Arc::clone(&self.factory);
        let pw = Zeroizing::new(keyring_passphrase.to_owned());
        let res = tokio::task::spawn_blocking(move || factory.verify_onboarding_passphrase(&pw))
            .await
            .map_err(|e| {
                DesktopError::Internal(format!("passphrase verification task failed: {e}"))
            })?;
        match res {
            Ok(()) => {
                if has_existing {
                    self.unlock_attempts.reset();
                }
                Ok(())
            }
            Err(error) => {
                if has_existing && is_wrong_secret(&error) {
                    self.unlock_attempts.record_failure(moment(&*self.clock));
                }
                Err(error)
            }
        }
    }

    /// Register a hardware passkey after OAuth and unlock the desktop.
    pub async fn onboarding_init_passkey(
        &self,
        input: OnboardingInitInput,
    ) -> Result<OnboardingInitResultDto> {
        let guard = self.generation.start();
        let auth = self
            .authenticated_sign_in(&input.sign_in_session_id)
            .await?;
        self.check_onboarding_passphrase(&input.keyring_passphrase)
            .await?;
        let (session, trust_anchor) = self.factory.complete_onboarding_init(&auth, &input).await?;
        let status = self.activate_session(guard, session, None).await?;
        self.sign_in_sessions
            .lock()
            .await
            .remove(&input.sign_in_session_id);
        Ok(OnboardingInitResultDto {
            status,
            trust_anchor,
        })
    }

    /// Recover with an enrolled hardware credential.
    pub async fn onboarding_recover(
        &self,
        input: OnboardingRecoverInput,
    ) -> Result<OnboardingRecoverResultDto> {
        let guard = self.generation.start();
        let auth = self
            .authenticated_sign_in(&input.sign_in_session_id)
            .await?;
        self.check_onboarding_passphrase(&input.keyring_passphrase)
            .await?;
        let (session, failed_vaults) = self
            .factory
            .complete_onboarding_recover(&auth, &input)
            .await?;
        let status = self.activate_session(guard, session, None).await?;
        self.sign_in_sessions
            .lock()
            .await
            .remove(&input.sign_in_session_id);
        Ok(OnboardingRecoverResultDto {
            status,
            failed_vaults,
        })
    }

    /// Starts Joiner-side device pairing for an authenticated onboarding session.
    pub async fn onboarding_start_pairing(
        &self,
        input: OnboardingPairInput,
    ) -> Result<PairingSessionDto> {
        cert::validate_device_name(&input.device_name)?;
        let auth = self
            .authenticated_sign_in(&input.sign_in_session_id)
            .await?;
        self.check_onboarding_passphrase(&input.keyring_passphrase)
            .await?;
        let (ticket, generated_text, qr) =
            decode_or_generate_joiner_ticket(input.ticket.as_deref(), &auth.did)?;

        let session_id = format!("joiner:{}", ticket.secret.session_id());
        let dto = PairingSessionDto {
            session_id: session_id.clone(),
            mode: "joiner".to_owned(),
            state: "AwaitingChallenge".to_owned(),
            ticket: generated_text,
            qr,
            sas_code: None,
            peer_device_name: Some(input.device_name.clone()),
            peer_device_kind: Some("full".to_owned()),
            peer_device_id: None,
            error: None,
        };
        let state = Arc::new(std::sync::Mutex::new(dto.clone()));
        let approval_tx = Arc::new(std::sync::Mutex::new(None));
        let (pairing_handle, cancelled) = ActivePairingHandle::new(&state, &approval_tx);
        self.pairing_sessions
            .lock()
            .await
            .insert(session_id, pairing_handle);

        let machine = Joiner::new(JoinerContext {
            secret: ticket.secret.clone(),
            expected_did: auth.did.clone(),
            keys: DeviceKeys::generate(),
            name: input.device_name.clone(),
            kind: DeviceKind::Full,
        });
        let channel = self
            .factory
            .open_onboarding_pairing_channel(&auth, &ticket.secret)
            .await?;

        spawn_onboarding_joiner_task(OnboardingJoinerTaskParams {
            auth,
            machine,
            channel,
            state,
            approval_tx,
            cancelled,
            factory: Arc::clone(&self.factory),
            session_arc: Arc::clone(&self.session),
            policy_arc: Arc::clone(&self.policy),
            generation_arc: Arc::clone(&self.generation),
            guard: self.generation.start(),
            last_lock_arc: Arc::clone(&self.last_lock_reason),
            clock_arc: Arc::clone(&self.clock),
            idle_ttl: self.idle_ttl,
            sign_in_sessions_arc: Arc::clone(&self.sign_in_sessions),
            sign_in_id: input.sign_in_session_id.clone(),
            passphrase: Zeroizing::new(input.keyring_passphrase.clone()),
        });

        Ok(dto)
    }

    /// Immediately locks the desktop session, zeroizing all memory and wiping
    /// concealed clipboard secrets.
    pub async fn lock_now(&self, reason: LockReasonDto) -> Result<DesktopStatusDto> {
        {
            let mut guard = self.session.lock().await;
            self.clear_session(&mut guard, reason).await;
        }
        self.notify_lock(reason);
        self.status().await
    }

    /// Resets the idle timer on UI interaction.
    pub async fn touch(&self) -> Result<DesktopStatusDto> {
        self.touch_activity().await;
        self.status().await
    }

    /// Switches the active account profile (`Personal`, `Work`, `Family`).
    pub async fn switch_profile(&self, did: &str) -> Result<DesktopStatusDto> {
        let _ = self.check_auto_lock().await;
        {
            let mut guard = self.session.lock().await;
            let rt = guard.as_mut().ok_or(DesktopError::Locked)?;
            rt.contents.0.switch_profile(did)?;
            rt.contents.0.sync_active_profile();

            if !rt.engines.contains_key(did)
                && let (Some(db_path), Some(store), Some(prot)) =
                    (&rt.live_db_path, &rt.keyring_store, &rt.protector)
            {
                let identity = rt
                    .contents
                    .0
                    .identity
                    .clone()
                    .ok_or_else(|| DesktopError::NotFound(format!("identity for {did}")))?;
                let session_cfg = rt
                    .contents
                    .0
                    .session
                    .clone()
                    .ok_or_else(|| DesktopError::NotFound(format!("session for {did}")))?;
                let engine = build_live_engine(
                    identity,
                    &session_cfg,
                    &rt.contents.0.db_key,
                    db_path,
                    store.clone(),
                    Arc::clone(prot),
                )
                .await?;
                rt.engines.insert(did.to_owned(), engine);
            }

            if let (Some(store), Some(prot)) = (&rt.keyring_store, &rt.protector) {
                let _ = store.switch_profile(prot.as_ref(), did)?;
            }
            rt.staged_imports.clear();
            rt.cached_dismissals.clear();
        }
        self.touch_activity().await;
        self.status().await
    }

    async fn active_engine(&self) -> Result<Arc<dyn EnginePort>> {
        if self.check_auto_lock().await.is_some() {
            return Err(DesktopError::Locked);
        }
        let guard = self.session.lock().await;
        let rt = guard.as_ref().ok_or(DesktopError::Locked)?;
        let engine = rt.active_engine()?;
        drop(guard);
        self.touch_activity().await;
        Ok(engine)
    }

    async fn all_unlocked_engines(&self) -> Result<Vec<(String, String, Arc<dyn EnginePort>)>> {
        if self.check_auto_lock().await.is_some() {
            return Err(DesktopError::Locked);
        }
        let guard = self.session.lock().await;
        let rt = guard.as_ref().ok_or(DesktopError::Locked)?;
        let mut out = Vec::new();
        for (did, eng) in &rt.engines {
            let label = rt
                .contents
                .0
                .profiles()
                .get(did)
                .map_or_else(|| did.clone(), |p| p.label.clone());
            out.push((did.clone(), label, Arc::clone(eng)));
        }
        drop(guard);
        self.touch_activity().await;
        Ok(out)
    }

    /// Lists vaults visible to the active account with rich counts.
    pub async fn list_vaults(&self) -> Result<Vec<VaultSummaryDto>> {
        let engine = self.active_engine().await?;
        let my_did = engine.did().to_owned();
        let vaults = engine.list_vaults().await?;
        let mut out = Vec::with_capacity(vaults.len());
        for vref in vaults {
            let Ok(view) = engine.read_vault(&vref).await else {
                continue;
            };
            let role = view
                .log
                .members()
                .get(&my_did)
                .map(|r| r.as_str().to_owned());
            let conflict_count = view
                .conflicts
                .values()
                .filter(|branches| !branches.is_empty())
                .count();
            out.push(VaultSummaryDto {
                vault: vref.as_str().to_owned(),
                name: view.name.clone(),
                epoch: view.epoch(),
                role,
                item_count: view.active_items().len(),
                trashed_count: view.trashed_items().len(),
                archived_count: view.archived_items().len(),
                conflict_count,
                expired_grant_count: view.expired_grants.len(),
                revocation_alert_count: view.revocation_alerts.len(),
                has_config: view.config_item().is_some(),
                warnings: view.warnings.clone(),
            });
        }
        Ok(out)
    }

    /// Creates a new vault (copying personal config if available).
    pub async fn create_vault(&self, name: &str, personal: bool) -> Result<VaultSummaryDto> {
        let engine = self.active_engine().await?;
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(DesktopError::InvalidInput("vault name is required".into()));
        }
        let policy = if personal {
            SpacePolicy::Personal
        } else {
            SpacePolicy::Members
        };
        let vref = engine.create_vault(trimmed, policy, None).await?;
        let personal_ref = VaultRef::parse(&format!(
            "at:space/{}/{}/{}",
            engine.did(),
            dern_core::nsid::VAULT_SPACE,
            dern_core::engine::PERSONAL_SKEY
        ))?;
        if let Ok(Some(cfg)) = engine.config(&personal_ref).await {
            let _ = engine.put_config(&vref, cfg.module, None).await;
        }
        let view = engine.open_vault(&vref).await?;
        let role = view
            .log
            .members()
            .get(engine.did())
            .map(|r| r.as_str().to_owned());
        let has_config = view.config_item().is_some();
        Ok(VaultSummaryDto {
            vault: vref.as_str().to_owned(),
            name: view.name,
            epoch: view.log.epoch(),
            role,
            item_count: 0,
            trashed_count: 0,
            archived_count: 0,
            conflict_count: 0,
            expired_grant_count: 0,
            revocation_alert_count: 0,
            has_config,
            warnings: view.warnings,
        })
    }

    /// Lists items across one or all vaults (active, archived, or trashed).
    pub async fn list_items(
        &self,
        vault: Option<&str>,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<ItemSummaryDto>> {
        let engine = self.active_engine().await?;
        let target_vaults = match vault {
            Some(v) => vec![resolve_vault_ref(engine.as_ref(), v).await?],
            None => engine.list_vaults().await?,
        };
        let mut items = Vec::new();
        for vref in target_vaults {
            let Ok(view) = engine.read_vault(&vref).await else {
                continue;
            };
            collect_view_items(&view, include_archived, include_trashed, &mut items);
        }
        items.sort_by_key(|a| a.name.to_lowercase());
        Ok(items)
    }

    /// Sub-10ms fuzzy Spotlight search across ALL unlocked accounts & vaults.
    pub async fn search_spotlight(&self, query: &str, limit: usize) -> Result<Vec<ItemSummaryDto>> {
        let engines = self.all_unlocked_engines().await?;
        let needle = query.trim().to_ascii_lowercase();
        let mut results = Vec::new();
        for (_did, _label, engine) in engines {
            let Ok(vaults) = engine.list_vaults().await else {
                continue;
            };
            for vref in vaults {
                let Ok(view) = engine.read_vault(&vref).await else {
                    continue;
                };
                for item in view.active_items().into_values() {
                    let score = if needle.is_empty() {
                        Some(100)
                    } else {
                        fuzzy_score_item(&needle, &view.name, item)
                    };
                    if let Some(sc) = score {
                        let mut dto = summary_from_view_item(&view, item);
                        dto.score = Some(sc);
                        results.push(dto);
                    }
                }
            }
        }
        results.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| b.favorite.cmp(&a.favorite))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        if limit > 0 && results.len() > limit {
            results.truncate(limit);
        }
        Ok(results)
    }

    /// Reads an actively viewed item with secret fields masked and public
    /// passkey/attachment metadata + live TOTP code.
    #[allow(clippy::too_many_lines)]
    pub async fn get_item(&self, vault: &str, name_or_id: &str) -> Result<ItemDetailDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.read_vault(&vref).await?;
        let cur = find_any_view_item(&view, name_or_id)?;

        let evaluated = if cur.plaintext.is_active() {
            engine
                .read_item(&vref, &cur.plaintext.name)
                .await
                .map_or_else(|_| serde_json::json!(&cur.plaintext.fields), |r| r.value)
        } else {
            serde_json::json!(&cur.plaintext.fields)
        };

        let cfg = engine.config(&vref).await.ok().flatten();
        let type_meta = type_secrecy_meta(&cur.plaintext.kind, cfg.as_ref());
        let mut field_dtos = Vec::new();
        let mut seen_keys = BTreeSet::new();
        let mut secret_vals = BTreeSet::new();

        for spec in &type_meta.fields {
            let val = cur.plaintext.fields.get(&spec.key);
            let is_secret = type_meta.is_secret(&cur.plaintext.kind, &spec.key, false);
            if is_secret && let Some(v) = val {
                secret_vals.insert(v.clone());
            }
            seen_keys.insert(spec.key.clone());
            field_dtos.push(build_field_dto(
                &spec.key,
                val.map(String::as_str),
                is_secret,
                false,
                spec.multiline,
                spec.required,
                spec.hint.clone(),
            ));
        }
        for (k, v) in &cur.plaintext.fields {
            if seen_keys.contains(k) {
                continue;
            }
            let is_secret = type_meta.is_secret(&cur.plaintext.kind, k, false);
            if is_secret {
                secret_vals.insert(v.clone());
            }
            field_dtos.push(build_field_dto(
                k,
                Some(v.as_str()),
                is_secret,
                false,
                v.contains('\n'),
                false,
                None,
            ));
        }

        let mut derived_fields = Vec::new();
        if let Some(obj) = evaluated.as_object() {
            for (k, v) in obj {
                if cur.plaintext.fields.contains_key(k) {
                    continue;
                }
                // A derived value can interpolate secrets in a form no
                // substring match finds (URL-encoded, split, hashed), so the
                // shared rule masks every one; it is revealed on request.
                let is_secret = type_meta.is_secret(&cur.plaintext.kind, k, true);
                let redacted = redact_evaluated_value_with_specs(
                    v,
                    &secret_vals,
                    cur.plaintext.kind.as_str(),
                    &type_meta.cue_secrets,
                    type_meta.open,
                );
                let str_val = Zeroizing::new(match redacted {
                    serde_json::Value::String(s) => s,
                    other => other.to_string(),
                });
                let mut dto = build_field_dto(
                    k,
                    Some(str_val.as_str()),
                    is_secret,
                    true,
                    false,
                    false,
                    Some("Derived by CUE".to_owned()),
                );
                dto.value_len = str_val.len();
                derived_fields.push(dto);
            }
        }

        let sections = cur
            .plaintext
            .sections
            .iter()
            .filter(|s| s.title != dern_core::item::PASSKEY_SECTION_TITLE)
            .map(|sec| CustomSectionDto {
                title: sec.title.clone(),
                fields: sec
                    .fields
                    .iter()
                    .map(|f| {
                        // Every custom field is secret, whatever its kind
                        // or label: anyone who can edit the item chooses
                        // both.
                        let is_secret = fields::is_secret_field(
                            cur.plaintext.kind.as_str(),
                            &f.label,
                            FieldSpecification::Open,
                        );
                        CustomFieldDto {
                            label: f.label.clone(),
                            value: (!is_secret).then(|| f.value.clone()),
                            masked_preview: is_secret.then(|| mask_secret_preview(&f.value)),
                            kind: f.kind,
                            secret: is_secret,
                            has_value: !f.value.is_empty(),
                            value_len: f.value.len(),
                        }
                    })
                    .collect(),
            })
            .collect();

        let passkeys = passkey::item_passkeys(&cur.plaintext)
            .unwrap_or_default()
            .into_iter()
            .map(|pk| PasskeySummaryDto {
                rp_id: pk.rp_id.clone(),
                rp_name: pk.rp_name.clone(),
                user_name: pk.user_name.clone(),
                user_display_name: pk.user_display_name.clone(),
                credential_id_b64: pk.credential_id_b64(),
                algorithm: pk.algorithm.name().to_owned(),
                sign_count: pk.sign_count,
                backup_eligible: pk.backup_eligible,
                backed_up: pk.backed_up,
                created_at: pk.created_at,
                updated_at: pk.updated_at,
            })
            .collect();

        let attachments = cur
            .plaintext
            .attachments
            .iter()
            .map(|att| AttachmentMetaDto {
                blob_id: att.blob_id.clone(),
                filename: att.filename.clone(),
                mime_type: att.mime_type.clone(),
                size_bytes: att.size_bytes,
                sha256_prefix: hex(&att.sha256_ciphertext.as_slice()
                    [..8.min(att.sha256_ciphertext.as_slice().len())]),
            })
            .collect();

        let live_totp = extract_totp_secret(&cur.plaintext).and_then(|sec| {
            totp_at(&sec, engine.now_secs()).ok().map(|t| TotpDto {
                code: t.code.clone(),
                period: t.period,
                remaining: t.remaining,
            })
        });

        let detail = ItemDetailDto {
            vault: view.vault.as_str().to_owned(),
            vault_name: view.name.clone(),
            item_id: cur.record.item_id.clone(),
            name: cur.plaintext.name.clone(),
            kind: cur.plaintext.kind.as_str().to_owned(),
            version: cur.record.version,
            fields: field_dtos,
            derived_fields,
            notes: cur.plaintext.notes.clone(),
            tags: cur.plaintext.tags.clone(),
            favorite: cur.plaintext.favorite,
            archived: cur.plaintext.archived,
            trashed: cur.plaintext.is_trashed(),
            needs_rotation: cur.plaintext.needs_rotation,
            urls: cur.plaintext.urls.clone(),
            sections,
            passkeys,
            attachments,
            live_totp,
            has_conflicts: !view.item_conflicts(&cur.record.item_id).is_empty(),
            created_at: cur.plaintext.created_at,
            updated_at: cur.plaintext.updated_at,
            deleted_at: cur.plaintext.deleted_at,
        };
        self.release(guard, detail).await
    }

    /// Reveals ONE actively viewed field for display in the inspector.
    /// Passkey private keys are strictly refused.
    pub async fn reveal_item_field(
        &self,
        vault: &str,
        item_id: &str,
        scope: &str,
        key: &str,
    ) -> Result<RevealedFieldDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.read_vault(&vref).await?;
        let cur = find_any_view_item(&view, item_id)?;

        if is_unrevealable_field(cur.plaintext.kind.as_str(), key) {
            return Err(DesktopError::Unauthorized(
                "passkey private keys cannot cross the WebView IPC boundary".into(),
            ));
        }

        let value = if scope == "field" {
            cur.plaintext
                .fields
                .get(key)
                .cloned()
                .ok_or_else(|| DesktopError::NotFound(format!("field {key}")))?
        } else if scope == "derived" {
            // A value CUE derives, which the item view masks because it can
            // carry secrets.
            self.reveal_derived_value(engine.as_ref(), &vref, cur, key)
                .await?
        } else if let Some(section_title) = scope.strip_prefix("section:") {
            if section_title == dern_core::item::PASSKEY_SECTION_TITLE {
                return Err(DesktopError::Unauthorized(
                    "passkey private keys cannot cross the WebView IPC boundary".into(),
                ));
            }
            cur.plaintext
                .sections
                .iter()
                .find(|s| s.title == section_title)
                .and_then(|s| s.fields.iter().find(|f| f.label == key))
                .map(|f| f.value.clone())
                .ok_or_else(|| {
                    DesktopError::NotFound(format!("custom field {section_title}.{key}"))
                })?
        } else {
            return Err(DesktopError::InvalidInput(format!(
                "unknown reveal scope {scope:?}"
            )));
        };

        let revealed = RevealedFieldDto {
            vault: vref.as_str().to_owned(),
            item_id: cur.record.item_id.clone(),
            scope: scope.to_owned(),
            key: key.to_owned(),
            value,
        };
        self.release(guard, revealed).await
    }

    /// The value CUE derives for `key` on `item`, evaluated with every
    /// unrevealable field in the vault replaced by a placeholder.
    ///
    /// A vault config can derive a field from any item's fields, in any
    /// form (interpolated, sliced, re-encoded), so masking known substrings
    /// cannot keep a passkey private key out of a derived value. Evaluating
    /// without the private keys can. A link is followed as the item view
    /// follows it, so a link to a `#Passkey` cannot reveal its private key
    /// either.
    async fn reveal_derived_value(
        &self,
        engine: &dyn EnginePort,
        vault: &VaultRef,
        item: &ViewItem,
        key: &str,
    ) -> Result<String> {
        let not_found = || DesktopError::NotFound(format!("derived field {key}"));
        // Only a field the item does not store is derived: the item view
        // lists exactly those.
        if item.plaintext.fields.contains_key(key) || !item.plaintext.is_active() {
            return Err(not_found());
        }
        let resolved = engine.read_item(vault, &item.plaintext.name).await?;
        if is_unrevealable_field(resolved.plaintext.kind.as_str(), key) {
            return Err(DesktopError::Unauthorized(
                "passkey private keys cannot cross the WebView IPC boundary".into(),
            ));
        }
        let config = engine
            .config(&resolved.vault)
            .await?
            .ok_or_else(not_found)?;
        dern_core::schema::validate_module(&config.module)?;
        let view = engine.read_vault(&resolved.vault).await?;

        let mut unrevealable = Vec::new();
        let mut items: BTreeMap<String, ItemData> = BTreeMap::new();
        for (name, view_item) in view.items() {
            if view_item.plaintext.kind.is_internal() {
                continue;
            }
            let kind = view_item.plaintext.kind.as_str();
            let mut fields = view_item.plaintext.fields.clone();
            for (field, value) in &mut fields {
                if is_unrevealable_field(kind, field) && !value.is_empty() {
                    unrevealable.push(Zeroizing::new(std::mem::replace(
                        value,
                        UNREVEALABLE_PLACEHOLDER.to_owned(),
                    )));
                }
            }
            items.insert(
                name.to_owned(),
                ItemData {
                    kind: view_item.plaintext.kind.clone(),
                    fields,
                },
            );
        }

        let target = resolved.plaintext.name.clone();
        let protected = BTreeSet::from([target.clone()]);
        let (evaluated, _warnings) = Evaluator::evaluate_isolated(
            self.evaluator.as_ref(),
            &config.module,
            &items,
            &protected,
        )?;
        let value = match evaluated
            .items
            .get(&target)
            .and_then(|value| value.get(key))
        {
            Some(serde_json::Value::String(value)) => value.clone(),
            Some(other) => other.to_string(),
            None => return Err(not_found()),
        };
        // The placeholder makes this unreachable; check anyway, so a change
        // to how items are evaluated fails closed.
        if unrevealable
            .iter()
            .any(|secret| value.contains(secret.as_str()))
        {
            return Err(DesktopError::Unauthorized(
                "passkey private keys cannot cross the WebView IPC boundary".into(),
            ));
        }
        Ok(value)
    }

    /// Copies a field or live TOTP code directly via [`ConcealedClipboard`] in
    /// Rust so secret values stay off JS clipboard APIs.
    pub async fn copy_item_field(
        &self,
        vault: &str,
        item_id: &str,
        scope: &str,
        key: &str,
    ) -> Result<ClipboardStatusDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.read_vault(&vref).await?;
        let cur = find_any_view_item(&view, item_id)?;

        if is_unrevealable_field(cur.plaintext.kind.as_str(), key) {
            return Err(DesktopError::Unauthorized(
                "passkey private keys cannot be copied".into(),
            ));
        }

        if scope == "totp" {
            let secret = extract_totp_secret(&cur.plaintext)
                .ok_or_else(|| DesktopError::NotFound("TOTP secret".into()))?;
            let totp = totp_at(&secret, engine.now_secs())?;
            let code = Zeroizing::new(totp.code.clone());
            return self
                .copy_guarded(guard, ClipboardKind::TotpCode, code.as_bytes())
                .await;
        }

        let cfg = engine.config(&vref).await.ok().flatten();
        let (val, is_secret) = if scope == "field" {
            let v = cur
                .plaintext
                .fields
                .get(key)
                .cloned()
                .ok_or_else(|| DesktopError::NotFound(format!("field {key}")))?;
            (
                Zeroizing::new(v),
                item_field_is_secret(&cur.plaintext.kind, key, cfg.as_ref()),
            )
        } else if let Some(section_title) = scope.strip_prefix("section:") {
            if section_title == dern_core::item::PASSKEY_SECTION_TITLE {
                return Err(DesktopError::Unauthorized(
                    "passkey private keys cannot be copied".into(),
                ));
            }
            let field = cur
                .plaintext
                .sections
                .iter()
                .find(|s| s.title == section_title)
                .and_then(|s| s.fields.iter().find(|f| f.label == key))
                .ok_or_else(|| {
                    DesktopError::NotFound(format!("custom field {section_title}.{key}"))
                })?;
            (
                Zeroizing::new(field.value.clone()),
                fields::is_secret_field(
                    cur.plaintext.kind.as_str(),
                    &field.label,
                    FieldSpecification::Open,
                ),
            )
        } else {
            return Err(DesktopError::InvalidInput(format!(
                "unknown scope {scope:?}"
            )));
        };

        let kind = if is_secret {
            ClipboardKind::SecretField
        } else {
            ClipboardKind::PublicField
        };
        self.copy_guarded(guard, kind, val.as_bytes()).await
    }

    /// Computes live TOTP code for an actively viewed item.
    pub async fn get_totp(&self, vault: &str, name_or_id: &str) -> Result<TotpDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.read_vault(&vref).await?;
        let cur = find_any_view_item(&view, name_or_id)?;
        let secret = extract_totp_secret(&cur.plaintext)
            .ok_or_else(|| DesktopError::NotFound(format!("TOTP secret on {name_or_id}")))?;
        let res = totp_at(&secret, engine.now_secs())?;
        let code = TotpDto {
            code: res.code.clone(),
            period: res.period,
            remaining: res.remaining,
        };
        self.release(guard, code).await
    }

    /// Creates an item, or updates the one the editor was opened on. An update
    /// carries over what the editor never saw: masked values left untouched,
    /// passkeys and attachments.
    pub async fn put_item(&self, input: PutItemInput) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), &input.vault).await?;
        let rec = match input.replaces.clone() {
            Some(base) => {
                let edit: RichItemEdit =
                    Box::new(move |current| edited_item(&input, Some(current)));
                engine
                    .update_rich_item(&vref, &base.item_id, base.version, edit)
                    .await?
            }
            None => {
                engine
                    .create_rich_item(&vref, edited_item(&input, None)?)
                    .await?
            }
        };
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Moves an item to Trash.
    pub async fn trash_item(&self, vault: &str, name_or_id: &str) -> Result<()> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let _ = engine.trash_item(&vref, name_or_id).await?;
        Ok(())
    }

    /// Restores a trashed item from Trash.
    pub async fn restore_trashed_item(
        &self,
        vault: &str,
        name_or_id: &str,
    ) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let rec = engine.restore_trashed_item(&vref, name_or_id).await?;
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Permanently purges a trashed item.
    pub async fn purge_trashed_item(&self, vault: &str, name_or_id: &str) -> Result<()> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let _ = engine.purge_trashed_item(&vref, name_or_id).await?;
        Ok(())
    }

    /// Toggles favourite flag.
    pub async fn set_favorite(
        &self,
        vault: &str,
        name_or_id: &str,
        favorite: bool,
    ) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let rec = engine
            .set_item_favorite(&vref, name_or_id, favorite)
            .await?;
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Toggles archived flag.
    pub async fn set_archived(
        &self,
        vault: &str,
        name_or_id: &str,
        archived: bool,
    ) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let rec = engine
            .set_item_archived(&vref, name_or_id, archived)
            .await?;
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Verified item version history with masked field diffs.
    pub async fn item_history(&self, vault: &str, name_or_id: &str) -> Result<Vec<ItemVersionDto>> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let cfg = engine.config(&vref).await.ok().flatten();
        let versions = engine.item_history(&vref, name_or_id).await?;
        let mut out = Vec::with_capacity(versions.len());
        let mut prev: Option<&ViewItem> = None;
        for v in &versions {
            let diffs = compute_version_diffs(prev, v, cfg.as_ref());
            out.push(ItemVersionDto {
                version: v.record.version,
                epoch: v.record.epoch,
                digest_hex: hex(&v.record.digest()),
                author_did: v.record.author.did.clone(),
                author_device: v.record.author.device.0.clone(),
                created_at: v.record.created_at.unwrap_or(v.plaintext.updated_at),
                name: v.plaintext.name.clone(),
                kind: v.plaintext.kind.as_str().to_owned(),
                archived: v.plaintext.archived,
                trashed: v.plaintext.is_trashed(),
                favorite: v.plaintext.favorite,
                diffs,
            });
            prev = Some(v);
        }
        out.reverse();
        self.release(guard, out).await
    }

    /// 1-click restore of a historical version (appends a new verified version).
    pub async fn restore_item_version(
        &self,
        vault: &str,
        name_or_id: &str,
        version: u64,
    ) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let rec = engine.restore_version(&vref, name_or_id, version).await?;
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Lists competing concurrent conflict copies in a vault.
    pub async fn list_conflicts(&self, vault: &str) -> Result<Vec<ItemConflictDto>> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let cfg = engine.config(&vref).await.ok().flatten();
        let conflicts = engine.list_conflicts(&vref).await?;
        Ok(conflicts
            .into_iter()
            .map(|c| ItemConflictDto {
                vault: vref.as_str().to_owned(),
                item_id: c.item_id,
                item_name: c.winner.plaintext.name.clone(),
                winner: conflict_branch_dto(&c.winner, true, cfg.as_ref()),
                branches: c
                    .branches
                    .iter()
                    .map(|b| conflict_branch_dto(b, false, cfg.as_ref()))
                    .collect(),
            })
            .collect())
    }

    /// Resolves a concurrent item conflict by selecting a branch digest.
    pub async fn resolve_conflict(
        &self,
        vault: &str,
        item_id: &str,
        branch_digest_hex: &str,
    ) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let digest_bytes = decode_hex_32(branch_digest_hex)?;
        let rec = engine
            .resolve_conflict_with_branch(&vref, item_id, digest_bytes)
            .await?;
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Uploads and encrypts a file attachment onto an item.
    pub async fn upload_attachment(
        &self,
        vault: &str,
        item_name_or_id: &str,
        filename: &str,
        mime_type: &str,
        data_b64: &str,
    ) -> Result<AttachmentMetaDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let bytes =
            Zeroizing::new(BASE64_STD.decode(data_b64.as_bytes()).map_err(|e| {
                DesktopError::InvalidInput(format!("invalid attachment base64: {e}"))
            })?);
        let att = engine
            .upload_attachment(&vref, item_name_or_id, filename, mime_type, &bytes)
            .await?;
        Ok(AttachmentMetaDto {
            blob_id: att.blob_id.clone(),
            filename: att.filename.clone(),
            mime_type: att.mime_type.clone(),
            size_bytes: att.size_bytes,
            sha256_prefix: hex(
                &att.sha256_ciphertext.as_slice()[..8.min(att.sha256_ciphertext.as_slice().len())]
            ),
        })
    }

    /// Downloads, verifies, and decrypts an attachment into a new private
    /// `0600` file in Dern's own downloads directory.
    ///
    /// The backend picks the directory and keeps only a sanitised final
    /// component of the stored filename. That filename comes from whoever
    /// last wrote the item, possibly another member of a shared vault, so it
    /// must never decide where the file lands. Existing files are never
    /// replaced.
    pub async fn download_attachment(
        &self,
        vault: &str,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<SavedAttachmentDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let (att, plain) = engine
            .download_attachment(&vref, item_name_or_id, blob_id)
            .await?;
        let directory = self.home.join(DOWNLOADS_DIRECTORY);
        let saved_path = self
            .write_guarded(
                guard,
                &directory,
                &attachment_file_name(&att.filename),
                &plain,
            )
            .await?;
        Ok(SavedAttachmentDto {
            attachment: AttachmentMetaDto {
                blob_id: att.blob_id.clone(),
                filename: att.filename.clone(),
                mime_type: att.mime_type.clone(),
                size_bytes: att.size_bytes,
                sha256_prefix: hex(&att.sha256_ciphertext.as_slice()
                    [..8.min(att.sha256_ciphertext.as_slice().len())]),
            },
            saved_path: saved_path.display().to_string(),
        })
    }

    /// Deletes an encrypted attachment from an item.
    pub async fn delete_attachment(
        &self,
        vault: &str,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<ItemDetailDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let rec = engine
            .delete_attachment(&vref, item_name_or_id, blob_id)
            .await?;
        self.get_item(&rec.vault, &rec.item_id).await
    }

    /// Generates a strong random password without outputting it to logs.
    #[must_use]
    pub fn generate_password(&self, length: u32, symbols: bool) -> String {
        let length = length.clamp(8, 128) as usize;
        let mut classes = vec![LOWER, UPPER, DIGITS];
        if symbols {
            classes.push(SYMBOLS);
        }
        let alphabet: Vec<char> = classes.iter().flat_map(|c| c.chars()).collect();
        loop {
            let password: String = (0..length)
                .map(|_| alphabet[OsRng.gen_range(0..alphabet.len())])
                .collect();
            if classes
                .iter()
                .all(|class| password.chars().any(|c| class.contains(c)))
            {
                return password;
            }
        }
    }

    /// Copies a freshly generated password directly to concealed clipboard.
    pub fn copy_generated_password(&self, password: &str) -> Result<ClipboardStatusDto> {
        self.clipboard
            .copy(ClipboardKind::GeneratedSecret, password.as_bytes())
    }

    /// Returns current concealed clipboard status.
    #[must_use]
    pub fn clipboard_status(&self) -> ClipboardStatusDto {
        let _ = self.clipboard.expire();
        self.clipboard.status()
    }

    /// Immediately wipes any concealed secret from the OS clipboard.
    pub fn wipe_clipboard(&self) -> Result<ClipboardStatusDto> {
        self.clipboard.wipe_now()?;
        Ok(self.clipboard_status())
    }

    /// Returns all built-in CUE core types and their editor field specs.
    #[must_use]
    pub fn list_core_types(&self) -> Vec<ItemTypeSpecDto> {
        core_types::names()
            .into_iter()
            .map(type_info_from_name)
            .collect()
    }

    /// Loads a vault's CUE config module and computes diff against the last
    /// pulled working copy.
    pub async fn get_cue_config(&self, vault: &str) -> Result<VaultConfigDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.read_vault(&vref).await?;
        let remote = engine.config(&vref).await?;
        let remote_version = remote.as_ref().map_or(0, |c| c.version);
        let remote_files = remote.map_or_else(default_vault_module, |c| c.module);

        let pulled = self.pulled_configs.lock().await;
        let (pulled_version, local_files) = match pulled.get(vref.as_str()) {
            Some((pv, files)) => (Some(*pv), files.clone()),
            None => (Some(remote_version), remote_files.clone()),
        };
        let diffs = compute_config_diffs(&local_files, &remote_files);
        Ok(VaultConfigDto {
            vault: vref.as_str().to_owned(),
            vault_name: view.name,
            remote_version,
            pulled_version,
            files: local_files,
            diffs,
        })
    }

    /// Pulls the latest remote CUE config module into the studio working copy.
    pub async fn pull_cue_config(&self, vault: &str) -> Result<VaultConfigDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.open_vault(&vref).await?;
        let remote = engine.config(&vref).await?;
        let remote_version = remote.as_ref().map_or(0, |c| c.version);
        let files = remote.map_or_else(default_vault_module, |c| c.module);
        self.pulled_configs
            .lock()
            .await
            .insert(vref.as_str().to_owned(), (remote_version, files.clone()));
        Ok(VaultConfigDto {
            vault: vref.as_str().to_owned(),
            vault_name: view.name,
            remote_version,
            pulled_version: Some(remote_version),
            files: files.clone(),
            diffs: compute_config_diffs(&files, &files),
        })
    }

    /// Evaluates a draft CUE module purely in memory via [`CueEvaluator`],
    /// returning validation diagnostics, `#Database.url` derived field
    /// previews, and `env` previews with all real vault secret values masked.
    pub async fn preview_cue_config(
        &self,
        vault: &str,
        draft_files: ConfigModule,
        sample_item: Option<SampleCueItemInput>,
    ) -> Result<CueEvalPreviewDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.read_vault(&vref).await?;

        if let Err(e) = dern_core::schema::validate_module(&draft_files) {
            return self
                .release(
                    guard,
                    CueEvalPreviewDto {
                        valid: false,
                        errors: vec![e.to_string()],
                        warnings: Vec::new(),
                        evaluated_items: BTreeMap::new(),
                        env_vars: BTreeMap::new(),
                    },
                )
                .await;
        }

        let draft_cfg = VaultConfig {
            module: draft_files.clone(),
            version: 0,
        };
        let mut items_data: BTreeMap<String, ItemData> = BTreeMap::new();
        let mut secret_vals: BTreeSet<String> = BTreeSet::new();
        let mut item_kinds: BTreeMap<String, ItemType> = BTreeMap::new();
        for (name, item) in view.items() {
            if item.plaintext.kind.is_internal() {
                continue;
            }
            let kind = &item.plaintext.kind;
            let masked_fields = mask_preview_item_fields(
                kind,
                &item.plaintext.fields,
                Some(&draft_cfg),
                &mut secret_vals,
            );
            item_kinds.insert((*name).to_owned(), kind.clone());
            items_data.insert(
                (*name).to_owned(),
                ItemData {
                    kind: kind.clone(),
                    fields: masked_fields,
                },
            );
        }

        if let Some(ref sample) = sample_item
            && let Ok(kind) = ItemType::parse(sample.kind.trim())
        {
            let masked_fields =
                mask_preview_item_fields(&kind, &sample.fields, Some(&draft_cfg), &mut secret_vals);
            item_kinds.insert(sample.name.clone(), kind.clone());
            items_data.insert(
                sample.name.clone(),
                ItemData {
                    kind,
                    fields: masked_fields,
                },
            );
        }

        let protected: BTreeSet<String> = items_data.keys().cloned().collect();
        let dto = build_cue_preview_dto(
            Evaluator::evaluate_isolated(
                self.evaluator.as_ref(),
                &draft_files,
                &items_data,
                &protected,
            ),
            &item_kinds,
            &draft_cfg,
            &secret_vals,
        );
        self.release(guard, dto).await
    }

    /// Pushes a modified CUE config module to the vault using optimistic
    /// concurrency (`base_version`).
    pub async fn push_cue_config(
        &self,
        vault: &str,
        module: ConfigModule,
        base_version: Option<u64>,
    ) -> Result<VaultConfigDto> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let new_ver = engine
            .put_config(&vref, module.clone(), base_version.filter(|&v| v > 0))
            .await?;
        self.pulled_configs
            .lock()
            .await
            .insert(vref.as_str().to_owned(), (new_ver, module));
        self.pull_cue_config(&vref.to_string()).await
    }

    /// Builds the visual device vouch tree with precomputed cascade revocations.
    pub async fn get_device_tree(&self) -> Result<DeviceTreeDto> {
        let engine = self.active_engine().await?;
        let account = engine.devices().await?;
        let anchor = engine.trust_anchor().await?;
        let my_id = engine.device_id();

        let mut all_devices: BTreeMap<DeviceId, (cert::VerifiedDevice, bool)> = BTreeMap::new();
        for (id, dev) in &account.devices {
            all_devices.insert(id.clone(), (dev.clone(), false));
        }
        for (id, dev) in &account.revoked_devices {
            all_devices.entry(id.clone()).or_insert((dev.clone(), true));
        }

        let mut children_map: BTreeMap<DeviceId, Vec<DeviceId>> = BTreeMap::new();
        for (id, (dev, _)) in &all_devices {
            if let Some(issuer) = &dev.issuer {
                children_map
                    .entry(issuer.clone())
                    .or_default()
                    .push(id.clone());
            }
        }

        let mut nodes = Vec::new();
        for (id, (dev, revoked)) in &all_devices {
            let children: Vec<String> = children_map
                .get(id)
                .map_or_default(|v| v.iter().map(|c| c.0.clone()).collect());
            let cascade = collect_descendants(id, &children_map);
            let would_revoke_self = *id == my_id || cascade.iter().any(|c| c == &my_id.0);
            nodes.push(DeviceTreeNodeDto {
                device_id: id.0.clone(),
                name: dev.name.clone(),
                kind: dev.kind.as_str().to_owned(),
                issuer: dev.issuer.as_ref().map(|i| i.0.clone()),
                is_current_device: *id == my_id,
                revoked: *revoked,
                children,
                cascade_revoke_ids: cascade,
                would_revoke_self,
            });
        }

        nodes.sort_by(|a, b| {
            a.issuer
                .is_some()
                .cmp(&b.issuer.is_some())
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let revoked_ids = account.revoked.iter().map(|id| id.0.clone()).collect();
        Ok(DeviceTreeDto {
            did: account.did,
            root_fingerprint: anchor.fingerprint,
            nodes,
            revoked_ids,
        })
    }

    /// Revokes a device (and all descendants it vouched for) and rotates owned
    /// vaults. Requires a fresh account passkey assertion.
    pub async fn revoke_device(
        &self,
        device_id: &str,
        auth: Option<RootAuthInput>,
    ) -> Result<Vec<String>> {
        let engine = self.active_engine().await?;
        let account_keys = self.resolve_account_keys(&engine, auth).await?;
        let rotated = engine
            .revoke_device(&account_keys, &DeviceId(device_id.to_owned()))
            .await?;
        drop(account_keys);
        Ok(rotated)
    }

    /// Starts Sponsor-side QR device pairing (either generating a QR ticket or
    /// accepting a Joiner's `dernpair:...` ticket).
    pub async fn start_pairing_sponsor(
        &self,
        ticket_str: Option<String>,
        use_root_auth: Option<RootAuthInput>,
        reauth: Option<ReauthInput>,
    ) -> Result<PairingSessionDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let my_did = engine.did().to_owned();
        let (root, certifier) = if let Some(auth) = use_root_auth {
            let (root, _) = engine.my_records().await?;
            let acct = self.resolve_account_keys(&engine, Some(auth)).await?;
            (root, Certifier::Root(acct))
        } else {
            let reauth = reauth.ok_or_else(|| {
                DesktopError::Unauthorized(
                    "fresh re-authentication is required to sponsor a device".into(),
                )
            })?;
            self.reauthenticate(&engine, &reauth).await?;
            engine.vouching_certifier().await?
        };

        let (ticket, generated_text, qr) =
            decode_or_generate_pairing_ticket(ticket_str.as_deref(), &my_did)?;

        let session_id = format!("{SPONSOR_SESSION_PREFIX}{}", ticket.secret.session_id());
        let dto = PairingSessionDto {
            session_id: session_id.clone(),
            mode: "sponsor".to_owned(),
            state: "AwaitingHello".to_owned(),
            ticket: generated_text,
            qr,
            sas_code: None,
            peer_device_name: None,
            peer_device_kind: None,
            peer_device_id: None,
            error: None,
        };
        let state = Arc::new(std::sync::Mutex::new(dto.clone()));
        let approval_tx = Arc::new(std::sync::Mutex::new(None));
        let (pairing_handle, cancelled) = ActivePairingHandle::new(&state, &approval_tx);

        let machine = Sponsor::new(SponsorContext {
            secret: ticket.secret.clone(),
            did: my_did,
            certifier,
            root,
            now: engine.now_secs(),
        });
        let mut channel = engine
            .open_pairing_channel(&ticket.secret, PairingRole::Sponsor)
            .await?;

        {
            let sess_guard = self.session.lock().await;
            if sess_guard.is_none() || !self.generation.still_valid(guard) {
                return Err(DesktopError::Locked);
            }
            self.pairing_sessions
                .lock()
                .await
                .insert(session_id.clone(), pairing_handle);
        }

        let st_clone = Arc::clone(&state);
        let tx_clone = Arc::clone(&approval_tx);
        let eng_clone = Arc::clone(&engine);
        let session_clone = Arc::clone(&self.session);
        let gen_clone = Arc::clone(&self.generation);
        tokio::spawn(async move {
            let hooks = DesktopSponsorHooks {
                engine: eng_clone,
                state: Arc::clone(&st_clone),
                approval_tx: tx_clone,
                session: session_clone,
                generation: gen_clone,
                guard,
                cancelled: cancelled.clone(),
            };
            let Some(res) =
                unless_cancelled(drive_sponsor(machine, &mut channel, &hooks), cancelled).await
            else {
                return;
            };
            let mut st = st_clone.lock().expect("lock");
            match res {
                Ok(dev) => {
                    "Done".clone_into(&mut st.state);
                    st.peer_device_name = Some(dev.name);
                    st.peer_device_kind = Some(dev.kind.as_str().to_owned());
                    st.peer_device_id = Some(dev.public.id.0);
                }
                Err(e) => {
                    "Failed".clone_into(&mut st.state);
                    st.error = Some(e.to_string());
                }
            }
        });

        self.release(guard, dto).await
    }

    /// Starts Joiner-side QR device pairing against an active account or ticket.
    pub async fn start_pairing_joiner(
        &self,
        device_name: String,
        kind: &str,
        ticket_str: Option<String>,
    ) -> Result<PairingSessionDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let my_did = engine.did().to_owned();
        let device_kind = match kind.trim().to_ascii_lowercase().as_str() {
            "machine" => DeviceKind::Machine,
            _ => DeviceKind::Full,
        };
        let (ticket, generated_text, qr) =
            decode_or_generate_pairing_ticket(ticket_str.as_deref(), &my_did)?;

        let session_id = format!("joiner:{}", ticket.secret.session_id());
        let dto = PairingSessionDto {
            session_id: session_id.clone(),
            mode: "joiner".to_owned(),
            state: "AwaitingChallenge".to_owned(),
            ticket: generated_text,
            qr,
            sas_code: None,
            peer_device_name: Some(device_name.clone()),
            peer_device_kind: Some(device_kind.as_str().to_owned()),
            peer_device_id: None,
            error: None,
        };
        let state = Arc::new(std::sync::Mutex::new(dto.clone()));
        let approval_tx = Arc::new(std::sync::Mutex::new(None));
        let (pairing_handle, cancelled) = ActivePairingHandle::new(&state, &approval_tx);

        let machine = Joiner::new(JoinerContext {
            secret: ticket.secret.clone(),
            expected_did: my_did,
            keys: DeviceKeys::generate(),
            name: device_name.clone(),
            kind: device_kind,
        });
        let mut channel = engine
            .open_pairing_channel(&ticket.secret, PairingRole::Joiner)
            .await?;

        {
            let sess_guard = self.session.lock().await;
            if sess_guard.is_none() || !self.generation.still_valid(guard) {
                return Err(DesktopError::Locked);
            }
            self.pairing_sessions
                .lock()
                .await
                .insert(session_id.clone(), pairing_handle);
        }

        let st_clone = Arc::clone(&state);
        let tx_clone = Arc::clone(&approval_tx);
        let factory = Arc::clone(&self.factory);
        let session_clone = Arc::clone(&self.session);
        let gen_clone = Arc::clone(&self.generation);
        tokio::spawn(async move {
            let commit_started = Arc::new(AtomicBool::new(false));
            let hooks = DesktopJoinerHooks {
                state: Arc::clone(&st_clone),
                approval_tx: tx_clone,
                cancelled: cancelled.clone(),
                commit_started: Arc::clone(&commit_started),
                persist: JoinerPersistTarget::Unlocked {
                    factory,
                    session: session_clone,
                    device_name,
                    generation: gen_clone,
                    guard,
                },
            };
            let Some(res) = unless_cancelled_before_commit(
                drive_joiner(machine, &mut channel, &hooks),
                cancelled,
                &commit_started,
            )
            .await
            else {
                return;
            };
            let mut st = st_clone.lock().expect("lock");
            match res {
                Ok(id) => {
                    "Done".clone_into(&mut st.state);
                    st.peer_device_id = Some(id.device.id().0);
                }
                Err(e) => {
                    "Failed".clone_into(&mut st.state);
                    st.error = Some(e.to_string());
                }
            }
        });

        self.release(guard, dto).await
    }

    /// Queries the current state of an active QR pairing session.
    pub async fn pairing_status(&self, session_id: &str) -> Result<PairingSessionDto> {
        let guard = self.pairing_sessions.lock().await;
        let handle = guard
            .get(session_id)
            .ok_or_else(|| DesktopError::NotFound(format!("pairing session {session_id}")))?;
        Ok(handle.state.lock().expect("lock").clone())
    }

    /// Confirms or rejects the 8-digit SAS comparison on a pending pairing
    /// session.
    ///
    /// Approving a sponsor session enrols a new device and wraps vault keys
    /// for it, so it needs an unlocked session, just like starting one.
    pub async fn respond_pairing(
        &self,
        session_id: &str,
        approved: bool,
    ) -> Result<PairingSessionDto> {
        if approved && session_id.starts_with(SPONSOR_SESSION_PREFIX) {
            self.active_engine().await?;
        }
        let guard = self.pairing_sessions.lock().await;
        let handle = guard
            .get(session_id)
            .ok_or_else(|| DesktopError::NotFound(format!("pairing session {session_id}")))?;
        if *handle.cancelled.borrow() {
            // A lock already denied it; only a denial is accepted.
            if approved {
                return Err(DesktopError::Locked);
            }
            return Ok(handle.state.lock().expect("lock").clone());
        }
        let tx = handle
            .approval_tx
            .lock()
            .expect("lock")
            .take()
            .ok_or_else(|| {
                DesktopError::InvalidInput("pairing session is not awaiting approval".into())
            })?;
        let _ = tx.send(approved);
        Ok(handle.state.lock().expect("lock").clone())
    }

    /// Lists members, roles, and TTL grant expiries for `vault`.
    pub async fn list_members(&self, vault: &str) -> Result<Vec<MemberDto>> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let view = engine.open_vault(&vref).await?;
        let expiries = view.log.expiries();
        let now = engine.now_secs();
        let me = engine.did().to_owned();
        let mut out = Vec::new();
        for (did, role) in view.log.members() {
            let expires_at = expiries.get(&did).copied();
            let confirmed = did == me || engine.is_confirmed(&did).await?;
            let fingerprint = engine
                .published_anchor(&did)
                .await
                .ok()
                .map(|a| a.fingerprint);
            out.push(MemberDto {
                is_self: did == me,
                role: role.as_str().to_owned(),
                expired: expires_at.is_some_and(|at| at <= now),
                expires_at,
                confirmed,
                fingerprint,
                did,
            });
        }
        Ok(out)
    }

    /// Resolves a handle or DID and returns its published root key fingerprint.
    pub async fn check_account(&self, handle_or_did: &str) -> Result<AccountCheckDto> {
        let engine = self.active_engine().await?;
        let clean = handle_or_did.trim().trim_start_matches('@');
        let did = if clean.starts_with("did:") {
            clean.to_owned()
        } else {
            engine.resolve_handle(clean).await?
        };
        let confirmed = did == engine.did() || engine.is_confirmed(&did).await?;
        let anchor = engine.published_anchor(&did).await?;
        Ok(AccountCheckDto {
            did,
            fingerprint: anchor.fingerprint,
            confirmed,
        })
    }

    /// Confirms and pins a member's root fingerprint after out-of-band check.
    pub async fn confirm_account(
        &self,
        did: &str,
        fingerprint: &str,
        reauth: ReauthInput,
    ) -> Result<AccountCheckDto> {
        let engine = self.active_engine().await?;
        self.reauthenticate(&engine, &reauth).await?;
        drop(reauth);
        let compact: String = fingerprint.chars().filter(|c| !c.is_whitespace()).collect();
        let anchor = TrustAnchor::parse(&format!("{}#{compact}", did.trim()))?;
        let _ = engine.confirm_account(&anchor).await?;
        Ok(AccountCheckDto {
            did: anchor.did,
            fingerprint: anchor.fingerprint,
            confirmed: true,
        })
    }

    /// Grants or updates a member's role and optional TTL grant on `vault`,
    /// returning the `dern://join/...` deep link.
    pub async fn share_vault(
        &self,
        vault: &str,
        did: &str,
        role: &str,
        ttl_secs: Option<u64>,
        reauth: Option<ReauthInput>,
    ) -> Result<String> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let parsed_role = Role::parse(role)?;
        if parsed_role == Role::Owner {
            let r = reauth.ok_or_else(|| {
                DesktopError::Unauthorized(
                    "fresh re-authentication is required to grant Owner role".into(),
                )
            })?;
            self.reauthenticate(&engine, &r).await?;
        }
        let expires_at = ttl_secs.map(|s| engine.now_secs().saturating_add(s));
        engine.share(&vref, did, parsed_role, expires_at).await?;
        engine.create_invite_link(&vref).await
    }

    /// Removes a member from `vault` and rotates the vault key.
    pub async fn unshare_vault(&self, vault: &str, did: &str) -> Result<u64> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        engine.unshare(&vref, did).await
    }

    /// Sweeps expired grants and revoked member devices, rotating if needed.
    pub async fn sweep_vault(&self, vault: &str) -> Result<Vec<String>> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        let (removed, _rot, _epoch) = engine.sweep_auto(&vref).await?;
        Ok(removed)
    }

    /// Rotates a vault's key.
    pub async fn rotate_vault(&self, vault: &str) -> Result<u64> {
        let engine = self.active_engine().await?;
        let vref = resolve_vault_ref(engine.as_ref(), vault).await?;
        engine.rotate(&vref).await
    }

    /// Joins a vault via `dern://join/...` invite link or reference + fingerprint.
    pub async fn join_vault(
        &self,
        link_or_ref: &str,
        fingerprint: Option<&str>,
    ) -> Result<VaultSummaryDto> {
        let engine = self.active_engine().await?;
        let trimmed = link_or_ref.trim();
        let view = if trimmed.starts_with("dern://join/") {
            engine.accept_invite_link(trimmed).await?
        } else {
            let vref = VaultRef::parse(trimmed)?;
            let anchor = fingerprint
                .map(|fp| {
                    let compact: String = fp.chars().filter(|c| !c.is_whitespace()).collect();
                    TrustAnchor::parse(&format!("{}#{compact}", vref.authority()))
                })
                .transpose()?;
            engine.join_vault(&vref, anchor.as_ref()).await?
        };
        let role = view
            .log
            .members()
            .get(engine.did())
            .map(|r| r.as_str().to_owned());
        Ok(VaultSummaryDto {
            vault: view.vault.as_str().to_owned(),
            name: view.name.clone(),
            epoch: view.epoch(),
            role,
            item_count: view.active_items().len(),
            trashed_count: view.trashed_items().len(),
            archived_count: view.archived_items().len(),
            conflict_count: view.conflicts.values().filter(|b| !b.is_empty()).count(),
            expired_grant_count: view.expired_grants.len(),
            revocation_alert_count: view.revocation_alerts.len(),
            has_config: view.config_item().is_some(),
            warnings: view.warnings.clone(),
        })
    }

    /// Runs a Watchtower security audit across all unlocked vaults, OAuth
    /// sessions, and synced `AccountIndex::watchtower_dismissals`.
    ///
    /// When `check_breaches` is `true`, HIBP k-Anonymity (`/range/<5-char>`)
    /// runs strictly inside the Rust backend (never via the `WebView`).
    pub async fn run_watchtower(
        &self,
        check_breaches: bool,
        include_archived: bool,
    ) -> Result<WatchtowerReportDto> {
        let engine = self.active_engine().await?;
        let now = engine.now_secs();
        let (oauth_sessions, cached_dismissals) = {
            let guard = self.session.lock().await;
            let rt = guard.as_ref().ok_or(DesktopError::Locked)?;
            let mut sessions = Vec::new();
            for profile in rt.contents.0.profiles().values() {
                if let Some(sess) = &profile.session
                    && let Some(oauth) = &sess.oauth
                {
                    sessions.push(OAuthSessionStatus {
                        did: profile.did.clone(),
                        handle: (!sess.identifier.is_empty()).then(|| sess.identifier.clone()),
                        expires_at: oauth.expires_at,
                        has_refresh_token: !oauth.refresh_token.is_empty(),
                        refresh_expires_at: None,
                        needs_reauthorization: false,
                    });
                }
            }
            (sessions, rt.cached_dismissals.clone())
        };

        let mut vault_refs = BTreeSet::new();
        for v in engine.known_vaults().await.unwrap_or_default() {
            vault_refs.insert(v);
        }
        for v in engine.list_vaults().await.unwrap_or_default() {
            vault_refs.insert(v);
        }

        let mut vault_inputs = Vec::new();
        let mut masked_hints: BTreeMap<(String, String), String> = BTreeMap::new();
        for vref in vault_refs {
            let Ok(view) = engine.read_vault(&vref).await else {
                continue;
            };
            for (item_id, item) in &view.latest {
                if let Some(hint) = build_masked_item_hint(&item.plaintext) {
                    masked_hints.insert((vref.as_str().to_owned(), item_id.clone()), hint);
                }
            }
            if let Ok(audit_in) = engine.vault_audit_input(&view).await {
                vault_inputs.push(audit_in);
            }
        }

        let dismissals = match engine.sync_account_index().await {
            Ok(idx) => {
                let mut guard = self.session.lock().await;
                if let Some(rt) = guard.as_mut() {
                    rt.cached_dismissals.clone_from(&idx.watchtower_dismissals);
                }
                idx.watchtower_dismissals
            }
            Err(_) => cached_dismissals,
        };

        let input = WatchtowerInput {
            vaults: vault_inputs,
            oauth_sessions,
            dismissals,
            now,
        };
        let cfg = WatchtowerConfig {
            check_breaches,
            include_archived,
            ..WatchtowerConfig::default()
        };
        let report = if check_breaches {
            if let Some(checker) = &self.breach_checker {
                WatchtowerEngine::with_checker(cfg, Arc::clone(checker))
                    .audit(&input)
                    .await
            } else {
                WatchtowerEngine::new(cfg)?.audit(&input).await
            }
        } else {
            WatchtowerEngine::new(cfg)?.audit(&input).await
        };

        self.touch_activity().await;
        Ok(map_watchtower_report(&report, &masked_hints))
    }

    /// Persists or restores a `WatchtowerDismissal` ID in the encrypted
    /// `AccountIndex` (`dern.index`) for the active account.
    pub async fn dismiss_watchtower_alert(&self, dismissal_id: &str, dismiss: bool) -> Result<()> {
        let id = dismissal_id.trim();
        if id.is_empty() {
            return Err(DesktopError::InvalidInput(
                "dismissal_id cannot be empty".into(),
            ));
        }
        let engine = self.active_engine().await?;
        let mut idx = engine.sync_account_index().await?;
        if dismiss {
            idx.watchtower_dismissals.insert(id.to_owned());
        } else {
            idx.watchtower_dismissals.remove(id);
        }
        engine.push_account_index(&idx).await?;
        {
            let mut guard = self.session.lock().await;
            if let Some(rt) = guard.as_mut() {
                rt.cached_dismissals = idx.watchtower_dismissals;
            }
        }
        self.touch_activity().await;
        Ok(())
    }

    // ─── Unified Secret Generator & Encrypted 30-Day History ──────────────────

    /// Generates a password, EFF Diceware passphrase, PIN, API token, or
    /// `Ed25519` `OpenSSH` keypair using `OsRng` rejection sampling, optionally
    /// recording it in encrypted Turso `generator_history`.
    pub async fn generate_secret(
        &self,
        input: GeneratorInput,
        domain: Option<String>,
        record_in_history: bool,
    ) -> Result<GeneratedSecretDto> {
        let req = to_generator_request(input)?;
        let out = generate(&req)?;
        let mut history_id = None;
        if record_in_history {
            let engine = self.active_engine().await?;
            let id = format!("gen-{}", hex(&random::<12>()));
            let clean_domain = domain
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let entry = GeneratorHistoryEntry::new(
                id.clone(),
                out.kind,
                Zeroizing::new(out.value.as_str().to_owned()),
                clean_domain,
                engine.now_secs(),
            );
            engine.record_generated(&entry).await?;
            history_id = Some(id);
            self.touch_activity().await;
        }
        Ok(GeneratedSecretDto {
            history_id,
            kind: out.kind.as_str().to_owned(),
            value: out.value.as_str().to_owned(),
            public_value: out.public_value.clone(),
            fingerprint: out.fingerprint.clone(),
            strength: map_strength(&out.strength),
        })
    }

    /// Computes live Shannon and effective entropy metrics for a candidate secret.
    #[must_use]
    pub fn measure_secret_strength(&self, secret: String) -> GeneratorStrengthDto {
        let buf = Zeroizing::new(secret);
        let st = measure_strength(&buf);
        map_strength(&st)
    }

    /// Lists locally generated secret history entries (30-day retention) with
    /// secret values masked — raw secrets require explicit reveal or direct copy.
    pub async fn list_generator_history(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistorySummaryDto>> {
        let engine = self.active_engine().await?;
        let entries = engine.generated_history(engine.now_secs(), limit).await?;
        self.touch_activity().await;
        Ok(entries
            .into_iter()
            .map(|e| GeneratorHistorySummaryDto {
                id: e.id.clone(),
                kind: e.kind.as_str().to_owned(),
                masked_preview: mask_secret_preview(&e.value),
                value_len: e.value.chars().count(),
                domain: e.domain.clone(),
                created_at: e.created_at,
            })
            .collect())
    }

    /// Explicitly reveals a single generator history entry by `id`.
    pub async fn reveal_generator_history_entry(
        &self,
        id: &str,
    ) -> Result<RevealedGeneratorEntryDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let entries = engine.generated_history(engine.now_secs(), None).await?;
        let found = entries
            .into_iter()
            .find(|e| e.id == id)
            .ok_or_else(|| DesktopError::NotFound(format!("generator history entry {id}")))?;
        self.touch_activity().await;
        let revealed = RevealedGeneratorEntryDto {
            id: found.id.clone(),
            kind: found.kind.as_str().to_owned(),
            value: found.value.as_str().to_owned(),
            domain: found.domain.clone(),
            created_at: found.created_at,
        };
        self.release(guard, revealed).await
    }

    /// Copies a single generator history entry directly to the concealed OS
    /// clipboard inside Rust without transmitting the secret to JS.
    pub async fn copy_generator_history_entry(&self, id: &str) -> Result<ClipboardStatusDto> {
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        let entries = engine.generated_history(engine.now_secs(), None).await?;
        let found = entries
            .into_iter()
            .find(|e| e.id == id)
            .ok_or_else(|| DesktopError::NotFound(format!("generator history entry {id}")))?;
        let status = self
            .copy_guarded(
                guard,
                ClipboardKind::GeneratedSecret,
                found.value.as_bytes(),
            )
            .await?;
        self.touch_activity().await;
        Ok(status)
    }

    /// Copies a generated secret directly to concealed OS clipboard (30s TTL).
    pub fn copy_generated_secret(&self, secret: &str) -> Result<ClipboardStatusDto> {
        let buf = Zeroizing::new(secret.to_owned());
        self.clipboard
            .copy(ClipboardKind::GeneratedSecret, buf.as_bytes())
    }

    /// Permanently clears all locally recorded encrypted generator history.
    pub async fn clear_generator_history(&self) -> Result<()> {
        let engine = self.active_engine().await?;
        engine.clear_generated_history().await?;
        self.touch_activity().await;
        Ok(())
    }

    // ─── Import & Encrypted Backup Studio ─────────────────────────────────────

    /// Parses an import file (`.1pux`, Bitwarden JSON/CSV, `.kdbx` v3/v4,
    /// Apple/Chrome/Edge/Firefox CSV, `.env`, JSON secrets, FIDO CXF, or
    /// `.dern-backup`), computes a dry-run preview & conflict matrix, and stages
    /// the zeroizing batch in Rust memory for `commit_import`.
    pub async fn preview_import(&self, input: ImportPreviewInput) -> Result<ImportPreviewDto> {
        let engine = self.active_engine().await?;
        let batch = parse_import_input(&input)?;

        let mut existing = Vec::new();
        for vref in engine.list_vaults().await? {
            if let Ok(view) = engine.read_vault(&vref).await {
                existing.extend(ExistingItemSummary::from_vault_view(&view));
            }
        }
        let preview = build_preview(&batch, &existing);
        let preview_id = format!("imp-{}", hex(&random::<8>()));
        let dto = map_import_preview(&preview_id, &batch, &preview);

        {
            let mut guard = self.session.lock().await;
            let rt = guard.as_mut().ok_or(DesktopError::Locked)?;
            rt.staged_imports.insert(preview_id, batch);
        }
        self.touch_activity().await;
        Ok(dto)
    }

    /// Commits a previously staged dry-run import batch using `default_policy`
    /// (`Skip | Rename | Overwrite | Merge`) and optional per-item overrides.
    pub async fn commit_import(
        &self,
        preview_id: &str,
        default_policy: ImportConflictPolicyDto,
        overrides: Vec<ImportOverrideInput>,
        new_vault_personal: bool,
        continue_on_item_error: bool,
    ) -> Result<ImportApplyReportDto> {
        let engine = self.active_engine().await?;
        let batch = {
            let mut guard = self.session.lock().await;
            let rt = guard.as_mut().ok_or(DesktopError::Locked)?;
            rt.staged_imports
                .remove(preview_id)
                .ok_or_else(|| DesktopError::NotFound(format!("staged import {preview_id}")))?
        };
        let mut per_item_overrides = BTreeMap::new();
        for ov in overrides {
            per_item_overrides.insert(
                (ov.vault_name, ov.item_name),
                map_conflict_policy(ov.policy),
            );
        }
        let options = ApplyOptions {
            destination: None,
            destinations: BTreeMap::new(),
            allow_shared: false,
            duplicate_policy: map_conflict_policy(default_policy),
            per_item_overrides,
            new_vault_policy: if new_vault_personal {
                SpacePolicy::Personal
            } else {
                SpacePolicy::Members
            },
            continue_on_item_error,
        };
        let report = engine.apply_import(&batch, &options).await?;
        drop(batch);
        self.touch_activity().await;
        Ok(map_apply_report(&report))
    }

    /// Discards and zeroizes a staged dry-run import batch without committing.
    pub async fn cancel_import(&self, preview_id: &str) -> Result<()> {
        let mut guard = self.session.lock().await;
        let rt = guard.as_mut().ok_or(DesktopError::Locked)?;
        let _ = rt.staged_imports.remove(preview_id);
        Ok(())
    }

    /// Inspects the authenticated unencrypted header of a `.dern-backup` archive
    /// without running Argon2id key derivation.
    pub fn inspect_dern_backup(&self, data_b64: Option<&str>) -> Result<BackupHeaderDto> {
        let bytes = read_import_bytes(data_b64, MAX_BACKUP_BYTES)?;
        let header = inspect_backup_header(&bytes)?;
        Ok(map_backup_header(&header))
    }

    /// Returns Dern's private folder for `folder`, creating it (`0700`) if
    /// it does not exist yet, so the UI can show the user where downloads
    /// and backups were saved.
    pub fn saved_files_folder(&self, folder: SavedFilesFolderDto) -> Result<PathBuf> {
        let directory = self.home.join(match folder {
            SavedFilesFolderDto::Downloads => DOWNLOADS_DIRECTORY,
            SavedFilesFolderDto::Backups => BACKUPS_DIRECTORY,
        });
        create_private_directory(&directory)?;
        Ok(directory)
    }

    /// Exports all readable vaults, CUE configs, rich items, passkeys, and
    /// attachments into an Argon2id + XChaCha20-Poly1305 `.dern-backup` archive.
    ///
    /// The archive goes into a new `0600` file in Dern's private backups
    /// directory and never back to the `WebView`. The `WebView` also supplies
    /// the password, so handing it the archive would hand it every secret,
    /// passkey private keys included.
    ///
    /// Whoever asks for the backup also chooses its password, so it needs
    /// fresh re-authentication (`reauth`), as a plaintext export does:
    /// being unlocked is not enough.
    pub async fn export_dern_backup(
        &self,
        reauth: ReauthInput,
        backup_password: String,
    ) -> Result<BackupExportSummaryDto> {
        let pw = Zeroizing::new(backup_password);
        if pw.is_empty() {
            return Err(DesktopError::InvalidInput(
                "backup password must not be empty".into(),
            ));
        }
        let guard = self.generation.start();
        let engine = self.active_engine().await?;
        self.reauthenticate(&engine, &reauth).await?;
        drop(reauth);
        let did = engine.did().to_owned();
        let now = engine.now_secs();
        let batch = engine.collect_backup_batch().await?;
        let vault_count = batch.vaults.len();
        let item_count = batch.total_items();
        let attachment_count = batch.total_attachments();
        let warnings = batch.warnings.iter().map(map_warning_dto).collect();
        let bytes = export_backup(
            &batch,
            &pw,
            &BackupOptions {
                account_did: Some(did.clone()),
                created_at: now,
                argon2: Argon2Params::DEFAULT,
            },
        )?;
        let target = self
            .write_guarded(
                guard,
                &self.home.join(BACKUPS_DIRECTORY),
                &format!("dern-backup-{now}.dern-backup"),
                &bytes,
            )
            .await?;
        self.touch_activity().await;
        Ok(BackupExportSummaryDto {
            did,
            created_at: now,
            saved_path: target.display().to_string(),
            size_bytes: bytes.len(),
            vault_count,
            item_count,
            attachment_count,
            warnings,
        })
    }

    /// Decrypts and restores a `.dern-backup` archive directly into the unlocked
    /// account using `default_policy`.
    pub async fn restore_dern_backup(
        &self,
        data_b64: Option<&str>,
        backup_password: String,
        default_policy: ImportConflictPolicyDto,
        new_vault_personal: bool,
    ) -> Result<ImportApplyReportDto> {
        let pw = Zeroizing::new(backup_password);
        if pw.is_empty() {
            return Err(DesktopError::InvalidInput(
                "backup password must not be empty".into(),
            ));
        }
        let bytes = read_import_bytes(data_b64, MAX_BACKUP_BYTES)?;
        let engine = self.active_engine().await?;
        let options = ApplyOptions {
            destination: None,
            destinations: BTreeMap::new(),
            allow_shared: false,
            duplicate_policy: map_conflict_policy(default_policy),
            per_item_overrides: BTreeMap::new(),
            new_vault_policy: if new_vault_personal {
                SpacePolicy::Personal
            } else {
                SpacePolicy::Members
            },
            continue_on_item_error: false,
        };
        let (_header, report) = engine.restore_engine_backup(&bytes, &pw, &options).await?;
        self.touch_activity().await;
        Ok(map_apply_report(&report))
    }

    /// Lists all pending and historical Authorization Host requests.
    #[must_use]
    pub fn list_approvals(&self) -> Vec<ApprovalRequestDto> {
        self.approvals.list()
    }

    /// Approves or denies an Authorization Host request.
    pub async fn resolve_approval(
        &self,
        id: &str,
        approved: bool,
        confirm_code: Option<&str>,
    ) -> Result<ApprovalRequestDto> {
        let _ = self.check_auto_lock().await;
        if approved && self.session.lock().await.is_none() {
            return Err(DesktopError::Locked);
        }
        let updated = self.approvals.resolve(id, approved, confirm_code)?;
        if updated.kind == ApprovalKindDto::NmhPairing
            && let Some(sid) = updated.item.as_deref()
            && let Some(confirmed) = self.nmh_pairings.lock().await.get_mut(sid)
        {
            *confirmed = approved;
        }
        Ok(updated)
    }

    /// Enqueues a Browser Extension E2E Native Messaging pairing prompt with
    /// 6-digit SAS confirmation into the Authorization Host queue.
    pub async fn enqueue_nmh_pairing_prompt(
        &self,
        session_id: String,
        origin: String,
        sas_code: String,
    ) -> ApprovalRequestDto {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.nmh_pairings
            .lock()
            .await
            .insert(session_id.clone(), false);
        self.approvals.push_prompt(ApprovalRequestDto {
            id: String::new(),
            kind: ApprovalKindDto::NmhPairing,
            summary: format!("Pair browser extension {origin} via 6-digit SAS"),
            origin: Some(origin),
            rp_id: None,
            user_name: None,
            vault: None,
            item: Some(session_id),
            sas_code: Some(sas_code),
            peer_process: None,
            peer_pid: None,
            key_id: None,
            ssh_namespace: None,
            uv_required: true,
            created_at: now,
            status: "pending".to_owned(),
        })
    }

    /// Enqueues a `WebAuthn` Passkey `UV=1` creation or assertion prompt.
    pub fn enqueue_passkey_prompt(
        &self,
        is_create: bool,
        rp_id: String,
        origin: String,
        user_name: String,
        vault: Option<String>,
        item: Option<String>,
    ) -> ApprovalRequestDto {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.approvals.push_prompt(ApprovalRequestDto {
            id: String::new(),
            kind: if is_create {
                ApprovalKindDto::CreatePasskey
            } else {
                ApprovalKindDto::AssertPasskey
            },
            summary: if is_create {
                format!("Create Passkey (UV=1) for {user_name} at {rp_id}")
            } else {
                format!("Sign in with Passkey (UV=1) as {user_name} on {rp_id}")
            },
            origin: Some(origin),
            rp_id: Some(rp_id),
            user_name: Some(user_name),
            vault,
            item,
            sas_code: None,
            peer_process: None,
            peer_pid: None,
            key_id: None,
            ssh_namespace: None,
            uv_required: true,
            created_at: now,
            status: "pending".to_owned(),
        })
    }

    /// Enqueues a CLI unlock prompt or SSH agent signing prompt.
    pub fn enqueue_host_prompt(
        &self,
        kind: ApprovalKindDto,
        summary: String,
        peer_process: Option<String>,
        peer_pid: Option<u32>,
        key_id: Option<String>,
        ssh_namespace: Option<String>,
    ) -> ApprovalRequestDto {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.approvals.push_prompt(ApprovalRequestDto {
            id: String::new(),
            kind,
            summary,
            origin: None,
            rp_id: None,
            user_name: None,
            vault: None,
            item: None,
            sas_code: None,
            peer_process,
            peer_pid,
            key_id,
            ssh_namespace,
            uv_required: matches!(kind, ApprovalKindDto::SshSign | ApprovalKindDto::CliUnlock),
            created_at: now,
            status: "pending".to_owned(),
        })
    }

    /// The account keys for a root-authorised operation, from a fresh
    /// hardware-key verification every time: no cached key and no earlier
    /// unlock stands in for it.
    async fn resolve_account_keys(
        &self,
        engine: &Arc<dyn EnginePort>,
        auth: Option<RootAuthInput>,
    ) -> Result<AccountKeys> {
        match auth {
            Some(RootAuthInput::Passkey) => self.hardware_key.verify(engine).await,
            None => Err(DesktopError::Unauthorized(
                "this needs fresh verification with your hardware security key".into(),
            )),
        }
    }

    /// Fresh re-authentication for an operation on `engine`'s account: the
    /// keyring passphrase, counted by the wrong-secret limiter, or the
    /// account's hardware security key. Being unlocked, and an OS protector
    /// such as Secret Service or DPAPI, never count.
    async fn reauthenticate(
        &self,
        engine: &Arc<dyn EnginePort>,
        input: &ReauthInput,
    ) -> Result<()> {
        match input {
            ReauthInput::HardwareKey => {
                let keys = self.hardware_key.verify(engine).await?;
                drop(keys);
                Ok(())
            }
            ReauthInput::Passphrase { passphrase } => {
                let _gate = self.unlock_gate.lock().await;
                let wait = self.unlock_attempts.wait_remaining(moment(&*self.clock));
                if wait > 0 {
                    return Err(DesktopError::TooManyAttempts(wait));
                }
                match self
                    .factory
                    .verify_passphrase(passphrase, engine.did())
                    .await
                {
                    Ok(()) => {
                        self.unlock_attempts.reset();
                        Ok(())
                    }
                    Err(error) => {
                        if is_wrong_secret(&error) {
                            self.unlock_attempts.record_failure(moment(&*self.clock));
                        }
                        Err(error)
                    }
                }
            }
        }
    }
}

/// Optional sample item submitted to CUE Schema Studio preview.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleCueItemInput {
    /// Sample item name.
    pub name: String,
    /// Sample item kind (e.g. `#Database`).
    pub kind: String,
    /// Sample item fields.
    pub fields: BTreeMap<String, String>,
}

impl Zeroize for SampleCueItemInput {
    fn zeroize(&mut self) {
        self.name.zeroize();
        self.kind.zeroize();
        while let Some((mut k, mut v)) = self.fields.pop_first() {
            k.zeroize();
            v.zeroize();
        }
    }
}

impl Drop for SampleCueItemInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SampleCueItemInput {}

/// Root authorization input for destructive account-level actions (`revoke_device`,
/// root-signed pairing). Zeroized on drop inside Rust.
#[derive(Clone, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RootAuthInput {
    /// Prompt for fresh verification with a hardware passkey.
    Passkey,
}

/// In-memory [`DesktopFactory`] backed by real `MemoryNetwork`, `MemoryTrust`,
/// `CueEvaluator`, `AccountKeys` for tests and offline verification.
pub struct InMemoryDesktopFactory {
    contents: Mutex<KeyringContents>,
    engines: BTreeMap<String, Arc<dyn EnginePort>>,
    account_keys: BTreeMap<String, AccountKeys>,
    expected_passphrase: Zeroizing<String>,
}

impl InMemoryDesktopFactory {
    /// Builds an in-memory factory with pre-enrolled multi-account engines
    /// (`Personal`, `Work`, `Family`, etc.).
    #[must_use]
    pub fn new(
        passphrase: impl Into<String>,
        contents: KeyringContents,
        engines: BTreeMap<String, Arc<dyn EnginePort>>,
        account_keys: BTreeMap<String, AccountKeys>,
    ) -> Self {
        Self {
            contents: Mutex::new(contents),
            engines,
            account_keys,
            expected_passphrase: Zeroizing::new(passphrase.into()),
        }
    }
}

#[async_trait]
impl DesktopFactory for InMemoryDesktopFactory {
    fn keyring_info(&self) -> Result<(bool, Option<String>)> {
        Ok((true, Some("argon2id-xchacha20poly1305".to_owned())))
    }

    async fn verify_passphrase(&self, passphrase: &str, did: &str) -> Result<()> {
        if passphrase != self.expected_passphrase.as_str() {
            return Err(DesktopError::Unauthorized("incorrect passphrase".into()));
        }
        if self.contents.lock().await.profile(did).is_none() {
            return Err(DesktopError::Unauthorized(
                "re-authentication failed: the account is missing from the keyring".into(),
            ));
        }
        Ok(())
    }

    fn available_protectors(&self) -> Vec<ProtectorKind> {
        host_available_protectors()
    }

    async fn unlock(
        &self,
        input: &UnlockInput,
        profile_did: Option<&str>,
    ) -> Result<UnlockedSession> {
        match input {
            UnlockInput::Passphrase { passphrase } => {
                if passphrase != self.expected_passphrase.as_str() {
                    return Err(DesktopError::Unauthorized("incorrect passphrase".into()));
                }
            }
            UnlockInput::SystemProtector { .. } => {}
        }
        let mut contents = self.contents.lock().await.clone();
        if let Some(did) = profile_did {
            contents.switch_profile(did)?;
        }
        contents.sync_active_profile();
        Ok(UnlockedSession::new_in_memory(
            contents,
            self.engines.clone(),
            self.account_keys.clone(),
        ))
    }

    async fn join_enroll(
        &self,
        identity: &LocalIdentity,
        _root: &RootRecord,
        label: &str,
    ) -> Result<()> {
        let mut contents = self.contents.lock().await;
        let (state, _) = DeviceState::Fresh
            .handle(DeviceEvent::BeginPairing)?
            .0
            .handle(DeviceEvent::Paired {
                did: identity.did.clone(),
                device: identity.device.id(),
            })?;
        let _ = contents.add_profile(AccountProfile::new(
            label,
            identity.did.clone(),
            Some(identity.clone()),
            state,
            None,
        ));
        Ok(())
    }
}

/// Default `ClipboardBackend` factory helper exposed for tests.
#[must_use]
pub fn default_clipboard_backend() -> Arc<dyn ClipboardBackend> {
    Arc::new(SystemClipboardBackend)
}

fn profiles_from_contents(contents: &KeyringContents) -> Vec<ProfileSummaryDto> {
    let active_did = contents.active_did.as_deref();
    contents
        .profiles()
        .values()
        .map(|p| {
            let state = match &p.state {
                DeviceState::Fresh => "fresh",
                DeviceState::Pairing => "pairing",
                DeviceState::Active { .. } => "active",
                DeviceState::Revoked { .. } => "revoked",
            };
            ProfileSummaryDto {
                did: p.did.clone(),
                label: p.label.clone(),
                handle: p
                    .session
                    .as_ref()
                    .map(|s| s.identifier.clone())
                    .filter(|s| !s.is_empty()),
                state: state.to_owned(),
                device_id: p.identity.as_ref().map(|i| i.device.id().0),
                active: active_did == Some(p.did.as_str()),
                has_session: p.session.is_some(),
            }
        })
        .collect()
}

async fn resolve_vault_ref(engine: &dyn EnginePort, arg: &str) -> Result<VaultRef> {
    if arg.starts_with("at:space/") {
        return Ok(VaultRef::parse(arg)?);
    }
    let mut found = Vec::new();
    for v in engine.list_vaults().await? {
        if let Ok(view) = engine.read_vault(&v).await
            && view.name.eq_ignore_ascii_case(arg)
        {
            found.push(v);
        }
    }
    match found.len() {
        0 => Err(DesktopError::NotFound(format!("vault {arg:?}"))),
        1 => Ok(found.remove(0)),
        _ => Err(DesktopError::InvalidInput(format!(
            "multiple vaults share name {arg:?}; pass at:space/..."
        ))),
    }
}

fn collect_view_items(
    view: &VaultView,
    include_archived: bool,
    include_trashed: bool,
    out: &mut Vec<ItemSummaryDto>,
) {
    for item in view.active_items().into_values() {
        out.push(summary_from_view_item(view, item));
    }
    if include_archived {
        for item in view.archived_items() {
            out.push(summary_from_view_item(view, item));
        }
    }
    if include_trashed {
        for item in view.trashed_items() {
            out.push(summary_from_view_item(view, item));
        }
    }
}

fn summary_from_view_item(view: &VaultView, item: &ViewItem) -> ItemSummaryDto {
    ItemSummaryDto {
        vault: view.vault.as_str().to_owned(),
        vault_name: view.name.clone(),
        item_id: item.record.item_id.clone(),
        name: item.plaintext.name.clone(),
        kind: item.plaintext.kind.as_str().to_owned(),
        tags: item.plaintext.tags.clone(),
        urls: item.plaintext.urls.iter().map(|u| u.url.clone()).collect(),
        favorite: item.plaintext.favorite,
        archived: item.plaintext.archived,
        trashed: item.plaintext.is_trashed(),
        has_totp: item.plaintext.has_totp(),
        has_passkey: item.plaintext.has_passkey(),
        needs_rotation: item.plaintext.needs_rotation,
        attachment_count: item.plaintext.attachments.len(),
        conflict_count: view.item_conflicts(&item.record.item_id).len(),
        updated_at: item.plaintext.updated_at,
        created_at: item.plaintext.created_at,
        deleted_at: item.plaintext.deleted_at,
        score: None,
    }
}

fn find_any_view_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(item) = view.latest.get(name_or_id)
        && !item.plaintext.deleted
        && !item.plaintext.kind.is_internal()
    {
        return Ok(item);
    }
    if let Some(item) = view.active_items().get(name_or_id).copied() {
        return Ok(item);
    }
    if let Some(item) = view
        .archived_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
    {
        return Ok(item);
    }
    if let Some(item) = view
        .trashed_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
    {
        return Ok(item);
    }
    Err(DesktopError::NotFound(format!("item {name_or_id}")))
}

fn extract_totp_secret(pt: &ItemPlaintext) -> Option<Zeroizing<String>> {
    pt.fields
        .get("totp")
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .or_else(|| {
            pt.sections.iter().find_map(|sec| {
                sec.fields
                    .iter()
                    .find(|f| f.kind == CustomFieldKind::Totp && !f.value.trim().is_empty())
                    .map(|f| f.value.clone())
            })
        })
        .map(Zeroizing::new)
}

#[allow(clippy::fn_params_excessive_bools)]
fn build_field_dto(
    key: &str,
    value: Option<&str>,
    secret: bool,
    derived: bool,
    multiline: bool,
    required: bool,
    hint: Option<String>,
) -> ItemFieldDto {
    let raw = value.unwrap_or("");
    ItemFieldDto {
        key: key.to_owned(),
        value: (!secret && !raw.is_empty()).then(|| raw.to_owned()),
        masked_preview: (secret && !raw.is_empty()).then(|| mask_secret_preview(raw)),
        secret,
        derived,
        multiline,
        required,
        hint,
        has_value: !raw.is_empty(),
        value_len: raw.chars().count(),
    }
}

fn fuzzy_score_item(needle: &str, vault_name: &str, item: &ViewItem) -> Option<u32> {
    let mut best: Option<u32> = None;
    let candidates = [
        (item.plaintext.name.as_str(), 120u32),
        (item.plaintext.kind.as_str(), 40u32),
        (vault_name, 30u32),
    ];
    for (hay, bonus) in candidates {
        if let Some(sc) = fuzzy_score(needle, &hay.to_ascii_lowercase()) {
            let total = sc + bonus;
            best = Some(best.map_or(total, |b| b.max(total)));
        }
    }
    for u in &item.plaintext.urls {
        if let Some(sc) = fuzzy_score(needle, &u.url.to_ascii_lowercase()) {
            let total = sc + 80;
            best = Some(best.map_or(total, |b| b.max(total)));
        }
    }
    for t in &item.plaintext.tags {
        if let Some(sc) = fuzzy_score(needle, &t.to_ascii_lowercase()) {
            let total = sc + 60;
            best = Some(best.map_or(total, |b| b.max(total)));
        }
    }
    if let Some(user) = item.plaintext.fields.get("username")
        && let Some(sc) = fuzzy_score(needle, &user.to_ascii_lowercase())
    {
        let total = sc + 90;
        best = Some(best.map_or(total, |b| b.max(total)));
    }
    best
}

fn fuzzy_score(needle: &str, haystack: &str) -> Option<u32> {
    if haystack == needle {
        return Some(1000);
    }
    if haystack.starts_with(needle) {
        return Some(750);
    }
    if let Some(pos) = haystack.find(needle) {
        return Some(500u32.saturating_sub(u32::try_from(pos).unwrap_or(400)));
    }
    let mut n_chars = needle.chars();
    let mut cur = n_chars.next()?;
    let mut matched = 0u32;
    let mut gap = 0u32;
    for ch in haystack.chars() {
        if ch == cur {
            matched += 1;
            match n_chars.next() {
                Some(next) => cur = next,
                None => return Some(200u32.saturating_add(matched * 10).saturating_sub(gap)),
            }
        } else if matched > 0 {
            gap += 1;
        }
    }
    None
}

fn compute_version_diffs(
    prev: Option<&ViewItem>,
    cur: &ViewItem,
    cfg: Option<&VaultConfig>,
) -> Vec<FieldDiffDto> {
    let mut diffs = Vec::new();
    let type_meta = type_secrecy_meta(&cur.plaintext.kind, cfg);
    let Some(prev_item) = prev else {
        for (k, v) in &cur.plaintext.fields {
            let sec = type_meta.is_secret(&cur.plaintext.kind, k, false);
            diffs.push(FieldDiffDto {
                key: k.clone(),
                change: "added".to_owned(),
                secret: sec,
                old_preview: None,
                new_preview: Some(if sec {
                    mask_secret_preview(v)
                } else {
                    v.clone()
                }),
            });
        }
        return diffs;
    };

    let mut keys: BTreeSet<&String> = prev_item.plaintext.fields.keys().collect();
    keys.extend(cur.plaintext.fields.keys());
    for k in keys {
        let sec = type_meta.is_secret(&cur.plaintext.kind, k, false);
        match (
            prev_item.plaintext.fields.get(k),
            cur.plaintext.fields.get(k),
        ) {
            (None, Some(new_v)) => diffs.push(FieldDiffDto {
                key: k.clone(),
                change: "added".to_owned(),
                secret: sec,
                old_preview: None,
                new_preview: Some(if sec {
                    mask_secret_preview(new_v)
                } else {
                    new_v.clone()
                }),
            }),
            (Some(old_v), None) => diffs.push(FieldDiffDto {
                key: k.clone(),
                change: "removed".to_owned(),
                secret: sec,
                old_preview: Some(if sec {
                    mask_secret_preview(old_v)
                } else {
                    old_v.clone()
                }),
                new_preview: None,
            }),
            (Some(old_v), Some(new_v)) if old_v != new_v => diffs.push(FieldDiffDto {
                key: k.clone(),
                change: "modified".to_owned(),
                secret: sec,
                old_preview: Some(if sec {
                    "•••••••• (previous)".to_owned()
                } else {
                    old_v.clone()
                }),
                new_preview: Some(if sec {
                    "•••••••• (updated)".to_owned()
                } else {
                    new_v.clone()
                }),
            }),
            _ => {}
        }
    }

    if prev_item.plaintext.name != cur.plaintext.name {
        diffs.push(FieldDiffDto {
            key: "name".to_owned(),
            change: "modified".to_owned(),
            secret: false,
            old_preview: Some(prev_item.plaintext.name.clone()),
            new_preview: Some(cur.plaintext.name.clone()),
        });
    }
    if prev_item.plaintext.notes != cur.plaintext.notes {
        diffs.push(FieldDiffDto {
            key: "notes".to_owned(),
            change: "modified".to_owned(),
            secret: false,
            old_preview: prev_item.plaintext.notes.clone(),
            new_preview: cur.plaintext.notes.clone(),
        });
    }
    if prev_item.plaintext.tags != cur.plaintext.tags {
        diffs.push(FieldDiffDto {
            key: "tags".to_owned(),
            change: "modified".to_owned(),
            secret: false,
            old_preview: Some(prev_item.plaintext.tags.join(", ")),
            new_preview: Some(cur.plaintext.tags.join(", ")),
        });
    }
    diffs
}

fn conflict_branch_dto(
    item: &ViewItem,
    is_winner: bool,
    cfg: Option<&VaultConfig>,
) -> ConflictBranchDto {
    let type_meta = type_secrecy_meta(&item.plaintext.kind, cfg);
    let kind = item.plaintext.kind.as_str();
    let fields = item
        .plaintext
        .fields
        .iter()
        .map(|(k, v)| {
            let sec = type_meta.is_secret(&item.plaintext.kind, k, false);
            build_field_dto(
                k,
                Some(v.as_str()),
                sec,
                false,
                v.contains('\n'),
                false,
                None,
            )
        })
        .collect();
    ConflictBranchDto {
        digest_hex: hex(&item.record.digest()),
        version: item.record.version,
        epoch: item.record.epoch,
        author_did: item.record.author.did.clone(),
        author_device: item.record.author.device.0.clone(),
        created_at: item.record.created_at.unwrap_or(item.plaintext.updated_at),
        name: item.plaintext.name.clone(),
        kind: kind.to_owned(),
        fields,
        notes: item.plaintext.notes.clone(),
        is_winner,
    }
}

fn default_vault_module() -> ConfigModule {
    core_types::module_with(&[
        "Secret",
        "Login",
        "Database",
        "ApiKey",
        "CreditCard",
        "SshKey",
        "Passkey",
    ])
    .unwrap_or_else(|_| {
        BTreeMap::from([
            ("cue.mod/module.cue".to_owned(), core_types::module_file()),
            ("vault.cue".to_owned(), core_types::vault_file()),
        ])
    })
}

fn compute_config_diffs(local: &ConfigModule, remote: &ConfigModule) -> Vec<ConfigFileDiffDto> {
    let mut paths: BTreeSet<&String> = local.keys().collect();
    paths.extend(remote.keys());
    let mut out = Vec::new();
    for path in paths {
        let loc = local.get(path).cloned();
        let rem = remote.get(path).cloned();
        let status = match (&loc, &rem) {
            (Some(_), None) => "added",
            (None, Some(_)) => "removed",
            (Some(a), Some(b)) if a != b => "modified",
            _ => "unchanged",
        };
        out.push(ConfigFileDiffDto {
            path: path.clone(),
            status: status.to_owned(),
            local_content: loc,
            remote_content: rem,
        });
    }
    out
}

fn redact_string_with_secrets(s: &str, secrets: &BTreeSet<String>) -> String {
    let mut out = s.to_owned();
    let mut sorted: Vec<&String> = secrets.iter().filter(|v| !v.is_empty()).collect();
    sorted.sort_by_key(|v| std::cmp::Reverse(v.len()));
    for secret in sorted {
        if out.contains(secret.as_str()) {
            out = out.replace(secret.as_str(), "••••••••");
        }
    }
    out
}

fn collect_descendants(
    root_id: &DeviceId,
    children_map: &BTreeMap<DeviceId, Vec<DeviceId>>,
) -> Vec<String> {
    let mut visited = BTreeSet::new();
    let mut queue = std::collections::VecDeque::new();
    if let Some(kids) = children_map.get(root_id) {
        for k in kids {
            queue.push_back(k.clone());
        }
    }
    while let Some(cur) = queue.pop_front() {
        if visited.insert(cur.0.clone())
            && let Some(kids) = children_map.get(&cur)
        {
            for k in kids {
                queue.push_back(k.clone());
            }
        }
    }
    visited.into_iter().collect()
}

fn decode_hex_32(s: &str) -> Result<[u8; 32]> {
    let clean = s.trim();
    if clean.len() != 64 {
        return Err(DesktopError::InvalidInput(
            "expected 64-character hex digest".into(),
        ));
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        out[i] = u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16)
            .map_err(|_| DesktopError::InvalidInput("invalid hex digest".into()))?;
    }
    Ok(out)
}

fn qr_matrix(text: &str) -> Result<QrMatrixDto> {
    let code = QrCode::new(text.as_bytes())
        .map_err(|e| DesktopError::Internal(format!("QR encode failed: {e}")))?;
    Ok(QrMatrixDto {
        width: code.width(),
        modules: code
            .to_colors()
            .into_iter()
            .map(|color| color == qrcode::Color::Dark)
            .collect(),
    })
}

/// Prefix of the identifiers of sponsor-side pairing sessions.
const SPONSOR_SESSION_PREFIX: &str = "sponsor:";

/// Directory under Dern's home that receives downloaded attachments.
const DOWNLOADS_DIRECTORY: &str = "downloads";

/// Directory under Dern's home that receives exported `.dern-backup` archives.
const BACKUPS_DIRECTORY: &str = "backups";

/// Creates `directory` if needed and restricts it to its owner (`0700` on
/// Unix).
fn create_private_directory(directory: &Path) -> Result<()> {
    std::fs::create_dir_all(directory)
        .map_err(|e| DesktopError::Internal(format!("creating directory: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| DesktopError::Internal(format!("setting permissions: {e}")))?;
    }
    Ok(())
}

/// Creates `directory` (`0700` on Unix) and writes `bytes` to a new `0600`
/// file named `file_name` inside it, adding ` (n)` before the extension
/// rather than replacing or following anything already there.
fn write_new_private_file(directory: &Path, file_name: &str, bytes: &[u8]) -> Result<PathBuf> {
    create_private_directory(directory)?;
    let (stem, extension) = match file_name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, Some(extension)),
        _ => (file_name, None),
    };
    for attempt in 0..1000_u32 {
        let candidate = match (attempt, extension) {
            (0, _) => file_name.to_owned(),
            (n, Some(extension)) => format!("{stem} ({n}).{extension}"),
            (n, None) => format!("{stem} ({n})"),
        };
        let path = directory.join(candidate);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = match options.open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(DesktopError::Internal(format!(
                    "opening {}: {e}",
                    path.display()
                )));
            }
        };
        file.write_all(bytes)
            .and_then(|()| file.flush())
            .map_err(|e| DesktopError::Internal(format!("writing {}: {e}", path.display())))?;
        return Ok(path);
    }
    Err(DesktopError::Internal(format!(
        "no free file name for {file_name} in {}",
        directory.display()
    )))
}

#[allow(clippy::too_many_arguments)]
async fn activate_unlocked_session(
    session_arc: &Mutex<Option<UnlockedSession>>,
    policy: &std::sync::Mutex<SessionState>,
    generation: &Generation,
    guard: Guard,
    last_lock_reason: &Mutex<Option<LockReasonDto>>,
    clock: &Arc<dyn ClockSource>,
    default_idle_ttl: Duration,
    mut session: UnlockedSession,
    idle_ttl_secs: Option<u64>,
) -> Result<()> {
    // The shared policy clamps the timeout to the range every client
    // allows, whatever the UI asked for.
    let session_policy = SessionPolicy::new(
        idle_ttl_secs
            .filter(|&s| s > 0)
            .unwrap_or(default_idle_ttl.as_secs()),
        DEFAULT_BACKGROUND_GRACE_SECS,
    );
    let now_mono = clock.now_mono();
    let now_wall = clock.now_wall();
    session.idle_ttl = Duration::from_secs(session_policy.idle_ttl_secs());
    session.last_activity_mono = now_mono;
    session.last_activity_wall = now_wall;
    session.last_tick_mono = now_mono;
    session.last_tick_wall = now_wall;

    {
        let mut slot = session_arc.lock().await;
        // Every lock bumps the generation under this mutex: one since the
        // unlock started wins, and the new session is wiped unused.
        if !generation.still_valid(guard) {
            session.zeroize_all();
            return Err(DesktopError::Locked);
        }
        if let Some(mut old) = slot.take() {
            old.zeroize_all();
        }
        {
            let mut state = policy
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.locked();
            let now = moment(&**clock);
            let _ = state.set_policy(session_policy, now);
            if let Decision::LockNow(_) = state.unlocked(UnlockOrigin::App, now) {
                // No usable clock: the policy fails closed.
                state.locked();
                session.zeroize_all();
                return Err(DesktopError::Locked);
            }
        }
        *slot = Some(session);
    }
    *last_lock_reason.lock().await = None;
    Ok(())
}

fn bridge_manual_callback(
    manual_rx: oneshot::Receiver<String>,
    cancel_rx: oneshot::Receiver<()>,
) -> oneshot::Receiver<ManualCallback> {
    let (cb_tx, cb_rx) = oneshot::channel::<ManualCallback>();
    tokio::spawn(async move {
        let mut manual_rx = Some(manual_rx);
        let mut cancel_rx = Some(cancel_rx);
        loop {
            tokio::select! {
                res = async { manual_rx.as_mut().expect("guarded").await }, if manual_rx.is_some() => {
                    match res {
                        Ok(query) => {
                            let _ = cb_tx.send(ManualCallback::CallbackQuery(query));
                            break;
                        }
                        Err(_) => manual_rx = None,
                    }
                }
                res = async { cancel_rx.as_mut().expect("guarded").await }, if cancel_rx.is_some() => {
                    match res {
                        Ok(()) => {
                            let _ = cb_tx.send(ManualCallback::Cancelled);
                            break;
                        }
                        Err(_) => cancel_rx = None,
                    }
                }
                else => break,
            }
        }
    });
    cb_rx
}

#[allow(clippy::too_many_arguments)]
fn spawn_oauth_completion_task(
    xrpc: Xrpc,
    resolver: Arc<PlcResolver>,
    auth: oauth::Authorization,
    loopback: Loopback,
    expected_state: String,
    cb_rx: oneshot::Receiver<ManualCallback>,
    handle: String,
    did: String,
    plc: String,
    state: Arc<std::sync::Mutex<SignInSessionDto>>,
    authenticated: Arc<Mutex<Option<AuthenticatedSignIn>>>,
) {
    tokio::spawn(async move {
        let outcome = complete_oauth_exchange(
            xrpc,
            resolver,
            auth,
            loopback,
            expected_state,
            cb_rx,
            handle,
            did,
            plc,
        )
        .await;
        match outcome {
            Ok(auth_ctx) => {
                let exists = auth_ctx.account_exists;
                let fp = auth_ctx.root_fingerprint.clone();
                let dev_count = auth_ctx.active_device_count;
                *authenticated.lock().await = Some(auth_ctx);
                let mut st = state.lock().expect("lock");
                if st.state != "cancelled" {
                    "authenticated".clone_into(&mut st.state);
                    st.auth_url = None;
                    st.account_exists = Some(exists);
                    st.root_fingerprint = fp;
                    st.active_device_count = dev_count;
                    st.error = None;
                }
            }
            Err(e) => {
                let mut st = state.lock().expect("lock");
                if st.state != "cancelled" {
                    "failed".clone_into(&mut st.state);
                    st.auth_url = None;
                    st.error = Some(e.to_string());
                }
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
async fn complete_oauth_exchange(
    xrpc: Xrpc,
    resolver: Arc<PlcResolver>,
    auth: oauth::Authorization,
    loopback: Loopback,
    expected_state: String,
    cb_rx: oneshot::Receiver<ManualCallback>,
    handle: String,
    did: String,
    plc: String,
) -> Result<AuthenticatedSignIn> {
    let query = Zeroizing::new(
        loopback
            .wait_with_manual(&expected_state, SIGN_IN_TIMEOUT, Some(cb_rx))
            .await
            .map_err(|e| DesktopError::Unauthorized(e.to_string()))?,
    );
    let grant = auth
        .complete(&xrpc, &query)
        .await
        .map_err(|e| DesktopError::Unauthorized(e.to_string()))?;
    let session =
        Session::oauth(xrpc, grant, None).map_err(|e| DesktopError::Unauthorized(e.to_string()))?;
    if session.did() != did {
        return Err(DesktopError::Unauthorized(format!(
            "signed in as {}, expected {did}",
            session.did()
        )));
    }
    let pds_used = session.pds().to_owned();
    let oauth_session = session.oauth_grant().await.as_ref().map(from_oauth_grant);
    let net = AtprotoNetwork::new(session, resolver);
    // The account's own identity space: absent or empty means no account.
    let served = match net.identity_records(&did).await {
        Ok(served) => served,
        Err(dern_core::Error::NotFound(_)) => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let account_exists = !served.is_empty();
    let (root_fingerprint, active_device_count) =
        match dern_core::identity::check(&did, &served, None, None, &BTreeSet::new()) {
            Ok(commit) => (
                Some(TrustAnchor::for_root(&did, commit.account.root.as_slice()).fingerprint),
                Some(commit.account.devices.len()),
            ),
            Err(_) => (None, None),
        };
    let session_config = SessionConfig {
        pds: pds_used.clone(),
        identifier: handle.clone(),
        password: String::new(),
        plc: plc.clone(),
        oauth: oauth_session,
    };
    Ok(AuthenticatedSignIn {
        handle,
        did,
        plc,
        pds: pds_used,
        account_exists,
        root_fingerprint,
        active_device_count,
        session_config,
        network: Some(net),
    })
}

async fn install_personal_core_types(
    engine: &Engine<AtprotoNetwork, TursoTrustStore, SystemClock>,
    did: &str,
) -> Result<()> {
    let personal = VaultRef::parse(&format!(
        "at:space/{did}/{}/{PERSONAL_SKEY}",
        nsid::VAULT_SPACE
    ))?;
    let module = core_types::module_with(&core_types::names()).map_err(|unknown| {
        DesktopError::InvalidInput(format!("unknown core types: {}", unknown.join(", ")))
    })?;
    engine.put_config(&personal, module, None).await?;
    Ok(())
}

fn decode_or_generate_joiner_ticket(
    raw_ticket: Option<&str>,
    did: &str,
) -> Result<(PairingTicket, Option<String>, Option<QrMatrixDto>)> {
    if let Some(raw) = raw_ticket.map(str::trim).filter(|s| !s.is_empty()) {
        let decoded = PairingTicket::decode(raw)?;
        if let Some(hint) = &decoded.did_hint
            && hint != did
        {
            return Err(DesktopError::Unauthorized(format!(
                "pairing ticket is for {hint}, not {did}"
            )));
        }
        Ok((decoded, None, None))
    } else {
        let t = PairingTicket::generate().with_did_hint(did);
        let encoded = t.encode();
        let qr_code = qr_matrix(encoded.as_str())?;
        Ok((t, Some(encoded.as_str().to_owned()), Some(qr_code)))
    }
}

struct OnboardingJoinerTaskParams {
    auth: AuthenticatedSignIn,
    machine: Joiner,
    channel: MailboxChannel<'static>,
    state: Arc<std::sync::Mutex<PairingSessionDto>>,
    approval_tx: Arc<std::sync::Mutex<Option<oneshot::Sender<bool>>>>,
    /// Set when a lock cancels the pairing.
    cancelled: watch::Receiver<bool>,
    factory: Arc<dyn DesktopFactory>,
    session_arc: Arc<Mutex<Option<UnlockedSession>>>,
    policy_arc: Arc<std::sync::Mutex<SessionState>>,
    generation_arc: Arc<Generation>,
    /// The generation when pairing started: a lock since refuses the unlock.
    guard: Guard,
    last_lock_arc: Arc<Mutex<Option<LockReasonDto>>>,
    clock_arc: Arc<dyn ClockSource>,
    idle_ttl: Duration,
    sign_in_sessions_arc: Arc<Mutex<BTreeMap<String, PendingSignInHandle>>>,
    sign_in_id: String,
    passphrase: Zeroizing<String>,
}

fn spawn_onboarding_joiner_task(mut p: OnboardingJoinerTaskParams) {
    tokio::spawn(async move {
        let commit_started = Arc::new(AtomicBool::new(false));
        let session_out = Arc::new(Mutex::new(None));
        let hooks = DesktopJoinerHooks {
            state: Arc::clone(&p.state),
            approval_tx: p.approval_tx,
            cancelled: p.cancelled.clone(),
            commit_started: Arc::clone(&commit_started),
            persist: JoinerPersistTarget::Onboarding {
                auth: Box::new(p.auth),
                passphrase: p.passphrase,
                factory: Arc::clone(&p.factory),
                session_out: Arc::clone(&session_out),
                generation: Arc::clone(&p.generation_arc),
                guard: p.guard,
            },
        };
        let Some(res) = unless_cancelled_before_commit(
            drive_joiner(p.machine, &mut p.channel, &hooks),
            p.cancelled,
            &commit_started,
        )
        .await
        else {
            return;
        };
        match res {
            Ok(id) => {
                let Some(unlocked) = session_out.lock().await.take() else {
                    let mut st = p.state.lock().expect("lock");
                    "Failed".clone_into(&mut st.state);
                    st.error = Some("pairing completed without enrolled session".into());
                    return;
                };
                let activated = activate_unlocked_session(
                    &p.session_arc,
                    &p.policy_arc,
                    &p.generation_arc,
                    p.guard,
                    &p.last_lock_arc,
                    &p.clock_arc,
                    p.idle_ttl,
                    unlocked,
                    None,
                )
                .await;
                p.sign_in_sessions_arc.lock().await.remove(&p.sign_in_id);
                let mut st = p.state.lock().expect("lock");
                if let Err(e) = activated {
                    "Failed".clone_into(&mut st.state);
                    st.error = Some(e.to_string());
                } else {
                    "Done".clone_into(&mut st.state);
                    st.peer_device_id = Some(id.device.id().0);
                }
            }
            Err(e) => {
                let mut st = p.state.lock().expect("lock");
                "Failed".clone_into(&mut st.state);
                st.error = Some(e.to_string());
            }
        }
    });
}

fn preview_secret_placeholder(kind: &str, key: &str) -> (String, bool) {
    match (kind, key) {
        ("#SshKey", "privateKey") => (
            "-----BEGIN OPENSSH PRIVATE KEY----- REDACTED -----END OPENSSH PRIVATE KEY-----"
                .to_owned(),
            true,
        ),
        ("#SshKey", "publicKey") => (
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIREDACTED".to_owned(),
            false,
        ),
        ("#Database", "scheme") => ("postgres".to_owned(), false),
        ("#Passkey", "signCount") => ("0".to_owned(), false),
        ("#CreditCard", "number") => ("4111111111111111".to_owned(), true),
        ("#CreditCard", "cvc") => ("000".to_owned(), true),
        ("#CreditCard", "pin") => ("0000".to_owned(), true),
        ("#Passport", "country") => ("AAA".to_owned(), false),
        ("#DrivingLicence", "country") => ("AA".to_owned(), false),
        ("#Passport" | "#DrivingLicence", "dateOfBirth" | "issued" | "expires") => {
            ("2000-01-01".to_owned(), false)
        }
        _ => ("redacted".to_owned(), true),
    }
}

struct TypeSecrecyMeta {
    fields: Vec<FieldSpecDto>,
    open: bool,
    cue_secrets: BTreeSet<String>,
    cue_derived: BTreeSet<String>,
}

impl TypeSecrecyMeta {
    fn is_secret(&self, kind: &ItemType, key: &str, derived: bool) -> bool {
        let spec = if let Some(declared) = self.fields.iter().find(|spec| spec.key == key) {
            FieldSpecification::Declared {
                secret: declared.secret || self.cue_secrets.contains(key),
                derived: derived || self.cue_derived.contains(key),
            }
        } else if derived && self.cue_derived.contains(key) {
            FieldSpecification::Declared {
                secret: self.cue_secrets.contains(key),
                derived: true,
            }
        } else if self.open {
            FieldSpecification::Open
        } else {
            FieldSpecification::Unknown
        };
        fields::is_secret_field(kind.as_str(), key, spec)
    }
}

fn type_secrecy_meta(kind: &ItemType, cfg: Option<&VaultConfig>) -> TypeSecrecyMeta {
    let name = kind.definition().unwrap_or("");
    let info = type_info_from_name(name);
    let mut fields = info.fields;
    let mut open = info.open;
    let mut cue_secrets = BTreeSet::new();
    let mut cue_derived = BTreeSet::new();

    if let Some(cfg) = cfg {
        let parsed = dern_cue::parse_types(cfg.module.values().map(String::as_str));
        if let Some(meta) = parsed.into_iter().find(|t| t.name == name) {
            open |= meta.open;
            for cf in meta.fields {
                if cf.secret {
                    cue_secrets.insert(cf.key.clone());
                }
                if cf.derived {
                    cue_derived.insert(cf.key.clone());
                }
                if let Some(existing) = fields.iter_mut().find(|f| f.key == cf.key) {
                    existing.secret |= cf.secret;
                    existing.required |= cf.required;
                    existing.multiline |= cf.multiline;
                    if existing.hint.is_none() {
                        existing.hint = cf.hint;
                    }
                } else if !cf.derived {
                    fields.push(FieldSpecDto {
                        key: cf.key,
                        required: cf.required,
                        secret: cf.secret,
                        multiline: cf.multiline,
                        hint: cf.hint,
                    });
                }
            }
        }
    }

    TypeSecrecyMeta {
        fields,
        open,
        cue_secrets,
        cue_derived,
    }
}

fn mask_preview_item_fields(
    kind: &ItemType,
    fields: &BTreeMap<String, String>,
    draft_cfg: Option<&VaultConfig>,
    secret_vals: &mut BTreeSet<String>,
) -> BTreeMap<String, String> {
    let meta = type_secrecy_meta(kind, draft_cfg);
    let mut masked = fields.clone();
    for (k, v) in &mut masked {
        if v.is_empty() {
            continue;
        }
        if is_unrevealable_field(kind.as_str(), k) {
            secret_vals.insert(std::mem::replace(v, UNREVEALABLE_PLACEHOLDER.to_owned()));
        } else if meta.is_secret(kind, k, false) {
            let (placeholder, record_original) = preview_secret_placeholder(kind.as_str(), k);
            let orig = std::mem::replace(v, placeholder);
            if record_original {
                secret_vals.insert(orig);
            }
        }
    }
    masked
}

fn build_cue_preview_dto(
    evaluated: dern_core::Result<(dern_core::schema::Evaluated, Vec<String>)>,
    item_kinds: &BTreeMap<String, ItemType>,
    draft_cfg: &VaultConfig,
    secret_vals: &BTreeSet<String>,
) -> CueEvalPreviewDto {
    match evaluated {
        Ok((eval, mut warnings)) => {
            let mut evaluated_items = BTreeMap::new();
            for (name, val) in eval.items {
                if let Some(kind) = item_kinds.get(&name) {
                    let meta = type_secrecy_meta(kind, Some(draft_cfg));
                    evaluated_items.insert(
                        name,
                        redact_evaluated_value_with_specs(
                            &val,
                            secret_vals,
                            kind.as_str(),
                            &meta.cue_secrets,
                            meta.open,
                        ),
                    );
                } else {
                    evaluated_items.insert(
                        name,
                        redact_evaluated_value_with_specs(
                            &val,
                            secret_vals,
                            "",
                            &BTreeSet::new(),
                            true,
                        ),
                    );
                }
            }
            let mut env_vars = BTreeMap::new();
            if let Some(env) = eval.env {
                if let Err(e) = validate_env(&env) {
                    warnings.push(format!("env policy: {e}"));
                }
                for (k, v) in env {
                    env_vars.insert(k, redact_string_with_secrets(&v, secret_vals));
                }
            }
            CueEvalPreviewDto {
                valid: true,
                errors: Vec::new(),
                warnings,
                evaluated_items,
                env_vars,
            }
        }
        Err(e) => CueEvalPreviewDto {
            valid: false,
            errors: vec![e.to_string()],
            warnings: Vec::new(),
            evaluated_items: BTreeMap::new(),
            env_vars: BTreeMap::new(),
        },
    }
}

fn decode_or_generate_pairing_ticket(
    ticket_str: Option<&str>,
    my_did: &str,
) -> Result<(PairingTicket, Option<String>, Option<QrMatrixDto>)> {
    if let Some(raw) = ticket_str.map(str::trim).filter(|s| !s.is_empty()) {
        Ok((PairingTicket::decode(raw)?, None, None))
    } else {
        let t = PairingTicket::generate().with_did_hint(my_did);
        let encoded = t.encode();
        let qr_code = qr_matrix(encoded.as_str())?;
        Ok((t, Some(encoded.as_str().to_owned()), Some(qr_code)))
    }
}

/// Whether the field `key` of an item of type `kind` is secret, by the
/// shared rule and what the type declares about the field in `cfg`.
fn item_field_is_secret(kind: &ItemType, key: &str, cfg: Option<&VaultConfig>) -> bool {
    type_secrecy_meta(kind, cfg).is_secret(kind, key, false)
}

#[allow(clippy::too_many_lines)]
fn type_info_from_name(name: &str) -> ItemTypeSpecDto {
    let f = |key: &str, required: bool, secret: bool| FieldSpecDto {
        key: key.to_owned(),
        required,
        secret,
        multiline: false,
        hint: None,
    };
    let hinted = |mut s: FieldSpecDto, hint: &str| {
        s.hint = Some(hint.to_owned());
        s
    };
    let multiline = |mut s: FieldSpecDto| {
        s.multiline = true;
        s
    };

    let (desc, fields, open) = match name {
        "Secret" => (
            "A single secret value.",
            vec![f("value", true, true)],
            false,
        ),
        "Login" => (
            "A website or service login.",
            vec![
                f("username", false, false),
                f("password", true, true),
                hinted(f("url", false, false), "https://..."),
                hinted(f("totp", false, true), "otpauth:// URI or base32 secret"),
            ],
            false,
        ),
        "Note" => ("Free text.", vec![multiline(f("text", true, false))], false),
        "Env" => ("Environment variables, one per field.", Vec::new(), true),
        "ApiKey" => (
            "An API key, optionally with its service and secret half.",
            vec![
                f("key", true, true),
                f("secret", false, true),
                f("service", false, false),
            ],
            false,
        ),
        "Database" => (
            "Database credentials; the URL is derived.",
            vec![
                f("user", true, false),
                f("password", true, true),
                f("host", true, false),
                hinted(f("port", false, false), "defaults to 5432"),
                f("name", true, false),
                hinted(
                    f("scheme", false, false),
                    "postgres (default), mysql or mongodb",
                ),
            ],
            false,
        ),
        "SshKey" => (
            "An SSH key pair.",
            vec![
                multiline(f("privateKey", true, true)),
                hinted(
                    f("publicKey", false, false),
                    "ssh-mldsa44-ed25519, ssh-ed25519, or ecdsa-sha2-...",
                ),
                f("passphrase", false, true),
            ],
            false,
        ),
        "CreditCard" => (
            "A payment card.",
            vec![
                f("holder", true, false),
                f("number", true, true),
                hinted(f("expiry", true, false), "MM/YY"),
                hinted(f("cvc", true, true), "3 or 4 digits"),
                hinted(f("pin", false, true), "4 to 8 digits"),
            ],
            false,
        ),
        "Passport" => (
            "A passport.",
            vec![
                f("number", true, true),
                hinted(f("country", true, false), "ISO 3166-1 alpha-3"),
                f("surname", true, false),
                f("givenNames", true, false),
                hinted(f("dateOfBirth", true, false), "YYYY-MM-DD"),
                hinted(f("issued", false, false), "YYYY-MM-DD"),
                hinted(f("expires", true, false), "YYYY-MM-DD"),
            ],
            false,
        ),
        "DrivingLicence" => (
            "A driving licence.",
            vec![
                f("number", true, true),
                hinted(f("country", true, false), "GB or GBR"),
                f("surname", true, false),
                f("givenNames", true, false),
                hinted(f("expires", true, false), "YYYY-MM-DD"),
                f("categories", false, false),
            ],
            false,
        ),
        "Passkey" => (
            "A WebAuthn / FIDO2 passkey.",
            vec![
                f("rpId", true, false),
                f("rpName", false, false),
                f("userName", true, false),
                f("userDisplayName", false, false),
                f("userHandle", false, false),
                f("credentialId", true, false),
                f("privateKey", true, true),
                f("publicKey", false, false),
                f("signCount", false, false),
            ],
            false,
        ),
        "BankAccount" => (
            "A bank account.",
            vec![
                f("bankName", true, false),
                f("accountHolder", false, false),
                f("accountType", false, false),
                f("routingNumber", false, false),
                f("accountNumber", true, true),
                f("iban", false, true),
                f("swiftBic", false, false),
                f("sortCode", false, false),
                f("branchPhone", false, false),
                f("pin", false, true),
            ],
            false,
        ),
        "CryptoWallet" => (
            "A cryptocurrency wallet.",
            vec![
                f("walletName", true, false),
                f("network", false, false),
                f("address", false, false),
                multiline(f("seedPhrase", false, true)),
                multiline(f("privateKey", false, true)),
                f("derivationPath", false, false),
                f("pin", false, true),
            ],
            false,
        ),
        "SoftwareLicense" => (
            "A software license key.",
            vec![
                f("product", true, false),
                f("version", false, false),
                f("licenseKey", true, true),
                f("registeredTo", false, false),
                f("email", false, false),
                f("company", false, false),
                hinted(f("purchaseDate", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("publisher", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Identity" => (
            "A personal identity and address.",
            vec![
                f("firstName", true, false),
                f("middleName", false, false),
                f("lastName", true, false),
                f("username", false, false),
                f("email", false, false),
                f("phone", false, false),
                hinted(f("birthDate", false, false), "YYYY-MM-DD"),
                f("company", false, false),
                f("jobTitle", false, false),
                f("street", false, false),
                f("city", false, false),
                f("region", false, false),
                f("postalCode", false, false),
                f("country", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Server" => (
            "A remote server and SSH credentials.",
            vec![
                f("host", true, false),
                f("port", false, false),
                f("username", true, false),
                f("password", false, true),
                multiline(f("sshKey", false, true)),
                f("adminUrl", false, false),
                f("hostingProvider", false, false),
            ],
            false,
        ),
        "WirelessRouter" => (
            "A Wi-Fi network and router admin credentials.",
            vec![
                f("ssid", true, false),
                f("password", true, true),
                f("security", false, false),
                f("adminUrl", false, false),
                f("adminUsername", false, false),
                f("adminPassword", false, true),
                f("macAddress", false, false),
                f("stationName", false, false),
            ],
            false,
        ),
        "MedicalRecord" => (
            "A medical record.",
            vec![
                f("patientName", true, false),
                hinted(f("date", false, false), "YYYY-MM-DD"),
                f("provider", false, false),
                f("providerPhone", false, false),
                f("reason", false, false),
                f("medication", false, false),
                f("dosage", false, false),
                f("policyNumber", false, false),
                f("groupNumber", false, false),
                f("bloodType", false, false),
                f("allergies", false, false),
                multiline(f("notes", false, false)),
            ],
            false,
        ),
        "Membership" => (
            "A club or organization membership.",
            vec![
                f("organization", true, false),
                f("memberName", false, false),
                f("memberId", true, false),
                f("pin", false, true),
                hinted(f("since", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("telephone", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Document" => (
            "A document reference.",
            vec![
                f("title", true, false),
                multiline(f("description", false, false)),
                f("category", false, false),
                hinted(f("issued", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("issuer", false, false),
                f("reference", false, false),
            ],
            false,
        ),
        _ => ("Custom CUE item type.", Vec::new(), true),
    };

    ItemTypeSpecDto {
        kind: format!("#{name}"),
        description: desc.to_owned(),
        fields,
        open,
    }
}

fn build_masked_item_hint(pt: &ItemPlaintext) -> Option<String> {
    match pt.kind.as_str() {
        "#Login" => pt
            .fields
            .get("username")
            .or_else(|| pt.fields.get("email"))
            .filter(|s| !s.is_empty())
            .map(|u| format!("{u} · ••••••••••••"))
            .or_else(|| {
                pt.fields
                    .get("password")
                    .filter(|s| !s.is_empty())
                    .map(|_| "••••••••••••".to_owned())
            }),
        "#Database" => {
            let user = pt.fields.get("user").map_or("", String::as_str);
            let host = pt.fields.get("host").map_or("", String::as_str);
            (!user.is_empty() || !host.is_empty()).then(|| format!("{user}@{host} · ••••••••••••"))
        }
        "#CreditCard" => pt
            .fields
            .get("expiry")
            .filter(|s| !s.is_empty())
            .map(|exp| format!("•••• •••• · exp {exp}")),
        _ => pt
            .fields
            .get("service")
            .or_else(|| pt.fields.get("userName"))
            .or_else(|| pt.fields.get("rpId"))
            .filter(|s| !s.is_empty())
            .map(|v| format!("{v} · ••••••••••••")),
    }
}

const fn watchtower_category_str(cat: WatchtowerCategory) -> &'static str {
    match cat {
        WatchtowerCategory::BreachedPassword => "breachedPassword",
        WatchtowerCategory::WeakPassword => "weakPassword",
        WatchtowerCategory::ReusedPassword => "reusedPassword",
        WatchtowerCategory::InsecureUrl => "insecureUrl",
        WatchtowerCategory::MissingTwoFactor => "missingTwoFactor",
        WatchtowerCategory::PasskeyAvailable => "passkeyAvailable",
        WatchtowerCategory::NeedsRotation => "needsRotation",
        WatchtowerCategory::ExpiredDocument => "expiredDocument",
        WatchtowerCategory::ExpiringDocument => "expiringDocument",
        WatchtowerCategory::ExpiredVaultGrant => "expiredVaultGrant",
        WatchtowerCategory::RevokedDeviceAlert => "revokedDeviceAlert",
        WatchtowerCategory::UnconfirmedMember => "unconfirmedMember",
        WatchtowerCategory::OAuthExpiring => "oauthExpiring",
    }
}

const fn watchtower_severity_str(sev: WatchtowerSeverity) -> &'static str {
    match sev {
        WatchtowerSeverity::Info => "info",
        WatchtowerSeverity::Low => "low",
        WatchtowerSeverity::Medium => "medium",
        WatchtowerSeverity::High => "high",
        WatchtowerSeverity::Critical => "critical",
    }
}

fn map_watchtower_finding(
    f: &WatchtowerFinding,
    masked_hints: &BTreeMap<(String, String), String>,
) -> WatchtowerFindingDto {
    let vault_str = f.vault.as_ref().map(|v| v.as_str().to_owned());
    let masked_hint = match (&vault_str, &f.item_id) {
        (Some(vs), Some(iid)) => masked_hints.get(&(vs.clone(), iid.clone())).cloned(),
        _ => None,
    };
    WatchtowerFindingDto {
        dismissal_id: f.dismissal_id.clone(),
        category: watchtower_category_str(f.category).to_owned(),
        severity: watchtower_severity_str(f.severity).to_owned(),
        title: f.title.clone(),
        detail: f.detail.clone(),
        recommendation: f.recommendation.clone(),
        vault: vault_str,
        vault_name: f.vault_name.clone(),
        item_id: f.item_id.clone(),
        item_name: f.item_name.clone(),
        item_kind: f.item_kind.clone(),
        masked_hint,
        subject_did: f.subject_did.clone(),
        service_domain: f.service_domain.clone(),
        documentation_url: f.documentation_url.clone(),
        breach_count: f.breach_count,
        expires_at: f.expires_at,
        reuse_group: f.reuse_group,
        related_items: f
            .related_items
            .iter()
            .map(|r| WatchtowerRelatedItemDto {
                vault: r.vault.as_str().to_owned(),
                vault_name: r.vault_name.clone(),
                item_id: r.item_id.clone(),
                item_name: r.item_name.clone(),
            })
            .collect(),
    }
}

fn map_watchtower_report(
    report: &WatchtowerReport,
    masked_hints: &BTreeMap<(String, String), String>,
) -> WatchtowerReportDto {
    WatchtowerReportDto {
        audited_at: report.audited_at,
        summary: WatchtowerSummaryDto {
            overall_score: report.summary.overall_score,
            total_items_audited: report.summary.total_items_audited,
            total_passwords_audited: report.summary.total_passwords_audited,
            breached_passwords: report.summary.breached_passwords,
            hibp_unavailable: report.summary.hibp_unavailable,
            weak_passwords: report.summary.weak_passwords,
            reused_passwords: report.summary.reused_passwords,
            insecure_urls: report.summary.insecure_urls,
            missing_two_factor: report.summary.missing_two_factor,
            passkey_upgrades: report.summary.passkey_upgrades,
            needs_rotation: report.summary.needs_rotation,
            expired_or_expiring_documents: report.summary.expired_or_expiring_documents,
            expired_vault_grants: report.summary.expired_vault_grants,
            revocation_alerts: report.summary.revocation_alerts,
            unconfirmed_members: report.summary.unconfirmed_members,
            expiring_oauth_sessions: report.summary.expiring_oauth_sessions,
            dismissed_count: report.summary.dismissed_count,
        },
        findings: report
            .findings
            .iter()
            .map(|f| map_watchtower_finding(f, masked_hints))
            .collect(),
        dismissed_findings: report
            .dismissed_findings
            .iter()
            .map(|f| map_watchtower_finding(f, masked_hints))
            .collect(),
        warnings: report.warnings.clone(),
    }
}

fn to_generator_request(input: GeneratorInput) -> Result<GeneratorRequest> {
    match input {
        GeneratorInput::Password {
            length,
            uppercase,
            lowercase,
            digits,
            symbols,
            exclude_ambiguous,
            custom_charset,
        } => Ok(GeneratorRequest::Password(PasswordOptions {
            length,
            uppercase,
            lowercase,
            digits,
            symbols,
            custom_charset,
            exclude_ambiguous,
        })),
        GeneratorInput::Passphrase {
            words,
            separator,
            case_style,
            include_number,
            include_symbol,
        } => {
            let case = match case_style.trim().to_ascii_lowercase().as_str() {
                "lower" => WordCase::Lower,
                "title" => WordCase::Title,
                "upper" => WordCase::Upper,
                "randomword" | "random_word" | "random-word" | "random" => WordCase::RandomWord,
                other => {
                    return Err(DesktopError::InvalidInput(format!(
                        "unknown passphrase case style {other:?}"
                    )));
                }
            };
            Ok(GeneratorRequest::Passphrase(PassphraseOptions {
                words,
                separator,
                case,
                include_number,
                include_symbol,
            }))
        }
        GeneratorInput::Pin {
            length,
            avoid_trivial,
        } => Ok(GeneratorRequest::Pin(PinOptions {
            length,
            avoid_trivial,
        })),
        GeneratorInput::ApiToken {
            format,
            byte_len,
            prefix,
        } => {
            let fmt = match format.trim().to_ascii_lowercase().as_str() {
                "hex" => ApiTokenFormat::Hex,
                "base64url" | "base64_url" | "b64" => ApiTokenFormat::Base64Url,
                "uuidv4" | "uuid_v4" | "uuid" => ApiTokenFormat::UuidV4,
                other => {
                    return Err(DesktopError::InvalidInput(format!(
                        "unknown API token format {other:?}"
                    )));
                }
            };
            Ok(GeneratorRequest::ApiToken(ApiTokenOptions {
                format: fmt,
                byte_len,
                prefix,
            }))
        }
        GeneratorInput::SshKey { comment, algorithm } => {
            to_ssh_generator_request(comment, algorithm.as_deref())
        }
    }
}

fn to_ssh_generator_request(comment: String, algorithm: Option<&str>) -> Result<GeneratorRequest> {
    let normalized = algorithm
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("ssh-ed25519");
    if normalized.eq_ignore_ascii_case("ssh-ed25519") || normalized.eq_ignore_ascii_case("ed25519")
    {
        Ok(GeneratorRequest::SshKey(SshKeyOptions { comment }))
    } else if normalized.eq_ignore_ascii_case("ssh-rsa") || normalized.eq_ignore_ascii_case("rsa") {
        Err(DesktopError::Unsupported(
            "RSA SSH keys are deferred under Dern's no-rsa policy; use ssh-mldsa44-ed25519 or ssh-ed25519"
                .into(),
        ))
    } else if normalized.eq_ignore_ascii_case("ssh-mldsa44-ed25519")
        || normalized.eq_ignore_ascii_case("mldsa44-ed25519")
        || normalized.eq_ignore_ascii_case("pqc")
    {
        Err(DesktopError::Unsupported(
            "post-quantum `ssh-mldsa44-ed25519` generation is not yet available in the generator; generate `ssh-ed25519` or store an existing `ssh-mldsa44-ed25519` `#SshKey` item for the SSH agent"
                .into(),
        ))
    } else {
        Err(DesktopError::InvalidInput(format!(
            "unsupported SSH key algorithm {normalized:?}; use ssh-ed25519 or ssh-mldsa44-ed25519"
        )))
    }
}

fn map_strength(st: &GeneratorStrength) -> GeneratorStrengthDto {
    GeneratorStrengthDto {
        theoretical_bits: st.theoretical_bits,
        shannon_bits: st.shannon_bits,
        effective_bits: st.effective_bits,
        level: st.level.as_str().to_owned(),
        pool_size: st.pool_size,
    }
}

/// Decodes an import file the `WebView` read through the user's file picker.
///
/// There is deliberately no path form: a path from the `WebView` would let
/// script there read any file the user can.
fn read_import_bytes(data_b64: Option<&str>, max_bytes: usize) -> Result<Zeroizing<Vec<u8>>> {
    let Some(b64) = data_b64.filter(|s| !s.trim().is_empty()) else {
        return Err(DesktopError::InvalidInput(
            "provide the file contents as base64".into(),
        ));
    };
    let trimmed = b64.trim();
    let too_large = || {
        DesktopError::InvalidInput(format!(
            "import payload exceeds {} MiB limit",
            max_bytes / (1024 * 1024)
        ))
    };
    if trimmed.len() > max_bytes.div_ceil(3) * 4 {
        return Err(too_large());
    }
    let decoded = Zeroizing::new(
        BASE64_STD
            .decode(trimmed)
            .map_err(|e| DesktopError::InvalidInput(format!("invalid base64 import: {e}")))?,
    );
    if decoded.len() > max_bytes {
        return Err(too_large());
    }
    Ok(decoded)
}

fn read_optional_bytes(data_b64: Option<&str>) -> Result<Option<Zeroizing<Vec<u8>>>> {
    if data_b64.is_some_and(|s| !s.trim().is_empty()) {
        Ok(Some(read_import_bytes(data_b64, MAX_IMPORT_FILE_BYTES)?))
    } else {
        Ok(None)
    }
}

fn utf8_from_bytes(bytes: &[u8]) -> Result<Zeroizing<String>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| DesktopError::InvalidInput("import file is not valid UTF-8 text".into()))?;
    Ok(Zeroizing::new(text.to_owned()))
}

fn parse_import_input(input: &ImportPreviewInput) -> Result<ImportBatch> {
    let max_bytes = if matches!(input.format, ImportFormatDto::DernBackup) {
        MAX_BACKUP_BYTES
    } else {
        MAX_IMPORT_FILE_BYTES
    };
    let bytes = read_import_bytes(input.data_b64.as_deref(), max_bytes)?;
    let limits = ImportLimits::default();
    let vname = input
        .vault_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Personal");
    let iname = input
        .item_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let batch = match input.format {
        ImportFormatDto::OnePux => import_1pux_with_limits(&bytes, &limits)?,
        ImportFormatDto::OnePasswordCsv => import_1password_csv(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::BitwardenJson => import_bitwarden_json(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::BitwardenCsv => import_bitwarden_csv(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::Kdbx => {
            let keyfile = read_optional_bytes(input.keyfile_b64.as_deref())?;
            let creds = KdbxCredentials {
                password: input.password.as_deref().filter(|p| !p.is_empty()),
                keyfile: keyfile.as_deref().map(Vec::as_slice),
            };
            import_kdbx_with_limits(&bytes, &creds, &limits)?
        }
        ImportFormatDto::ApplePasswordsCsv => {
            import_apple_passwords_csv(&utf8_from_bytes(&bytes)?)?
        }
        ImportFormatDto::ChromeCsv => import_chrome_csv(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::EdgeCsv => import_edge_csv(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::FirefoxCsv => import_firefox_csv(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::BrowserCsv => import_browser_csv(&utf8_from_bytes(&bytes)?)?,
        ImportFormatDto::DotEnv => {
            let mode = if input.smart_split.unwrap_or(true) {
                DotEnvMode::SmartSplit
            } else {
                DotEnvMode::SingleEnvItem
            };
            import_dotenv(
                &utf8_from_bytes(&bytes)?,
                vname,
                iname.unwrap_or("env"),
                mode,
            )?
        }
        ImportFormatDto::JsonSecrets => {
            import_json_secrets(&utf8_from_bytes(&bytes)?, vname, iname.unwrap_or("secrets"))?
        }
        ImportFormatDto::FidoCxf => import_cxf_batch(&utf8_from_bytes(&bytes)?, vname)?,
        ImportFormatDto::DernBackup => {
            let pw = input
                .password
                .as_deref()
                .filter(|p| !p.is_empty())
                .ok_or_else(|| {
                    DesktopError::InvalidInput(
                        "backup password is required for .dern-backup".into(),
                    )
                })?;
            let (_header, batch) = import_backup(&bytes, pw)?;
            batch
        }
    };
    Ok(batch)
}

const fn map_conflict_policy(policy: ImportConflictPolicyDto) -> DuplicatePolicy {
    match policy {
        ImportConflictPolicyDto::Skip => DuplicatePolicy::Skip,
        ImportConflictPolicyDto::Merge => DuplicatePolicy::Merge,
        ImportConflictPolicyDto::Rename => DuplicatePolicy::CreateConflictCopy,
        ImportConflictPolicyDto::Overwrite => DuplicatePolicy::Overwrite,
    }
}

const fn map_duplicate_policy_to_dto(policy: DuplicatePolicy) -> ImportConflictPolicyDto {
    match policy {
        DuplicatePolicy::Skip => ImportConflictPolicyDto::Skip,
        DuplicatePolicy::Merge => ImportConflictPolicyDto::Merge,
        DuplicatePolicy::CreateConflictCopy => ImportConflictPolicyDto::Rename,
        DuplicatePolicy::Overwrite => ImportConflictPolicyDto::Overwrite,
    }
}

const fn map_warning_code(code: WarningCode) -> &'static str {
    match code {
        WarningCode::NormalizedField => "normalizedField",
        WarningCode::MalformedField => "malformedField",
        WarningCode::UnsupportedFeature => "unsupportedFeature",
        WarningCode::OversizedEntrySkipped => "oversizedEntrySkipped",
        WarningCode::FallbackType => "fallbackType",
        WarningCode::DuplicateInBatch => "duplicateInBatch",
        WarningCode::EmptySecret => "emptySecret",
        WarningCode::PossiblyIncomplete => "possiblyIncomplete",
    }
}

fn map_warning_dto(w: &dern_import::ImportWarning) -> ImportWarningDto {
    ImportWarningDto {
        vault_name: w.vault_name.clone(),
        item_name: w.item_name.clone(),
        code: map_warning_code(w.code).to_owned(),
        message: w.message.clone(),
    }
}

fn map_import_preview(
    preview_id: &str,
    batch: &ImportBatch,
    preview: &ImportPreview,
) -> ImportPreviewDto {
    let mut items = Vec::new();
    for v in &batch.vaults {
        for (idx, it) in v.items.iter().enumerate() {
            let pk_count = if it.plaintext.kind.as_str() == "#Passkey" && it.passkeys.is_empty() {
                1
            } else {
                it.passkeys.len()
            };
            items.push(ImportItemPreviewDto {
                vault_name: v.name.clone(),
                item_index: idx,
                name: it.plaintext.name.clone(),
                kind: it.plaintext.kind.as_str().to_owned(),
                tags: it.plaintext.tags.clone(),
                has_totp: it.plaintext.has_totp(),
                passkey_count: pk_count,
                attachment_count: it.attachments.len(),
            });
        }
    }

    ImportPreviewDto {
        preview_id: preview_id.to_owned(),
        source: preview.source.label().to_owned(),
        planned_vaults: preview
            .planned_vaults
            .iter()
            .map(|pv| ImportPlannedVaultDto {
                name: pv.name.clone(),
                item_count: pv.item_count,
                attachment_count: pv.attachment_count,
                passkey_count: pv.passkey_count,
                type_counts: pv.type_counts.clone(),
                required_core_types: pv.required_core_types.clone(),
            })
            .collect(),
        total_items: preview.total_items,
        total_attachments: preview.total_attachments,
        total_attachment_bytes: preview.total_attachment_bytes,
        total_passkeys: preview.total_passkeys,
        type_breakdown: preview.type_breakdown.clone(),
        conflicts: preview
            .conflicts
            .iter()
            .map(|c| ImportConflictDto {
                vault_name: c.vault_name.clone(),
                item_index: c.item_index,
                imported_name: c.imported_name.clone(),
                imported_kind: c.imported_kind.clone(),
                existing_item_id: c.existing_item_id.clone(),
                existing_name: c.existing_name.clone(),
                reason: match c.reason {
                    ConflictReason::SameName => "sameName".to_owned(),
                    ConflictReason::SameCredentialId => "sameCredentialId".to_owned(),
                    ConflictReason::SameUrlAndUsername => "sameUrlAndUsername".to_owned(),
                },
                suggested_policy: map_duplicate_policy_to_dto(c.suggested_policy),
            })
            .collect(),
        warnings: preview.warnings.iter().map(map_warning_dto).collect(),
        items,
        security_reminder: preview.security_reminder.clone(),
    }
}

fn map_apply_report(report: &ApplyReport) -> ImportApplyReportDto {
    ImportApplyReportDto {
        created_vaults: report
            .created_vaults
            .iter()
            .map(|(name, _)| name.clone())
            .collect(),
        written_items: report.written_items,
        skipped_items: report.skipped_items,
        merged_items: report.merged_items,
        uploaded_attachments: report.uploaded_attachments,
        imported_passkeys: report.imported_passkeys,
        warnings: report.warnings.iter().map(map_warning_dto).collect(),
    }
}

fn map_backup_header(header: &BackupHeader) -> BackupHeaderDto {
    BackupHeaderDto {
        format: header.format.clone(),
        version: header.version,
        created_at: header.created_at,
        account_did: header.account_did.clone(),
        kdf: header.kdf.clone(),
        m_cost: header.m_cost,
        t_cost: header.t_cost,
        p_cost: header.p_cost,
        cipher: header.cipher.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::{attachment_file_name, write_new_private_file};

    #[test]
    fn attachment_file_name_keeps_one_safe_component() {
        assert_eq!(attachment_file_name("cert.pub"), "cert.pub");
        assert_eq!(
            attachment_file_name("../home/victim/.ssh/authorized_keys"),
            "authorized_keys"
        );
        assert_eq!(
            attachment_file_name("..\\..\\AppData\\evil.bat"),
            "evil.bat"
        );
        assert_eq!(attachment_file_name("/etc/passwd"), "passwd");
        assert_eq!(attachment_file_name(".bashrc"), "bashrc");
        assert_eq!(attachment_file_name(".."), "attachment");
        assert_eq!(attachment_file_name("dir/"), "attachment");
        assert_eq!(attachment_file_name("C:evil\u{0}.txt"), "Cevil.txt");
        assert_eq!(attachment_file_name("a<b>c:d\"e|f?g*h.txt"), "abcdefgh.txt");
    }

    #[test]
    fn attachment_file_name_never_names_a_windows_device() {
        assert_eq!(attachment_file_name("CON"), "_CON");
        assert_eq!(attachment_file_name("nul.txt"), "_nul.txt");
        assert_eq!(attachment_file_name("Aux.tar.gz"), "_Aux.tar.gz");
        assert_eq!(attachment_file_name("com1.log"), "_com1.log");
        assert_eq!(attachment_file_name("LPT9"), "_LPT9");
        assert_eq!(attachment_file_name("COM\u{b9}.txt"), "_COM\u{b9}.txt");
        assert_eq!(attachment_file_name("CONOUT$"), "_CONOUT$");
        assert_eq!(attachment_file_name("PRN .txt"), "_PRN .txt");
        assert_eq!(attachment_file_name("console.txt"), "console.txt");
        assert_eq!(attachment_file_name("com10.txt"), "com10.txt");
        assert_eq!(attachment_file_name("COM"), "COM");
        assert_eq!(attachment_file_name("nulls.csv"), "nulls.csv");
        assert_eq!(attachment_file_name("\u{e9}\u{e9}.txt"), "\u{e9}\u{e9}.txt");
    }

    #[test]
    fn attachment_file_name_drops_trailing_dots_and_spaces() {
        assert_eq!(attachment_file_name("report.pdf. . "), "report.pdf");
        assert_eq!(attachment_file_name("notes..."), "notes");
        assert_eq!(attachment_file_name(". . ."), "attachment");
        assert_eq!(attachment_file_name("nul. "), "_nul");
    }

    #[test]
    fn write_new_private_file_never_leaves_its_directory_or_replaces() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let directory = tmp.path().join("downloads");
        let first = write_new_private_file(&directory, "a.txt", b"one").expect("first");
        let second = write_new_private_file(&directory, "a.txt", b"two").expect("second");
        assert_eq!(first, directory.join("a.txt"));
        assert_eq!(second, directory.join("a (1).txt"));
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
    }

    #[test]
    fn allow_insecure_plc_does_not_enable_insecure_xrpc() {
        assert!(super::allow_insecure_plc("http://127.0.0.1:2582"));
        if std::env::var_os("DERN_DEVNET").is_none() {
            assert!(!super::allow_insecure_xrpc(Some("https://pds.example")));
            assert!(!super::allow_insecure_xrpc(None));
        }
        assert!(super::allow_insecure_xrpc(Some("http://127.0.0.1:2583")));
    }
}
