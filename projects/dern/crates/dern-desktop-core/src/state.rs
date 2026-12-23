//! Shared IPC DTOs, errors, redaction helpers, and authorization queue state.
//!
//! # Security invariant
//!
//! No DTO in this module may ever carry raw vault keys, device private keys,
//! account root/KEM keys, Master Passwords, or `DERN-A1` Secret Keys back to
//! the `WebView` JS layer. Secret item fields are returned masked by default and
//! only a single actively viewed field can be revealed on demand.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dern_agent::{ActionKind, ApprovalHandler, LockReason};
use dern_core::item::{CustomFieldKind, UrlBinding};
use dern_session::fields::{self, FieldSpecification};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::oneshot;
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Typed error returned by desktop backend commands.
#[derive(Debug, Error)]
pub enum DesktopError {
    /// Vault / keyring is currently locked.
    #[error("vault is locked")]
    Locked,
    /// Too many wrong secrets in a row: the next unlock must wait this many
    /// seconds.
    #[error("too many unlock attempts; try again in {0}s")]
    TooManyAttempts(u64),
    /// Item, vault, profile, or resource was not found.
    #[error("not found: {0}")]
    NotFound(String),
    /// Invalid user input or request parameters.
    #[error("invalid input: {0}")]
    InvalidInput(String),
    /// Authorization or cryptographic verification failure.
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    /// Operation not supported on this platform or mode.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// Core Dern error.
    #[error("{0}")]
    Core(#[from] dern_core::Error),
    /// Agent error.
    #[error("{0}")]
    Agent(#[from] dern_agent::AgentError),
    /// Watchtower audit error.
    #[error("{0}")]
    Watchtower(#[from] dern_watchtower::Error),
    /// Importer / backup error.
    #[error("{0}")]
    Import(#[from] dern_import::ImportError),
    /// I/O or internal backend error.
    #[error("{0}")]
    Internal(String),
}

/// Convenience result alias for desktop backend operations.
pub type Result<T> = std::result::Result<T, DesktopError>;

/// Wire-safe lock reason mirrored to the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockReasonDto {
    /// Explicit lock requested by user.
    Manual,
    /// Idle auto-lock timeout elapsed.
    IdleTimeout,
    /// Wall-clock jumped ahead across OS suspend/sleep.
    SleepJump,
    /// OS sleep / suspend event.
    OsSleep,
    /// OS screen lock / session lock event.
    OsScreenLock,
    /// Application shutdown.
    Shutdown,
}

impl From<dern_session::LockReason> for LockReasonDto {
    fn from(reason: dern_session::LockReason) -> Self {
        use dern_session::LockReason as Session;
        match reason {
            Session::Idle | Session::Background => Self::IdleTimeout,
            Session::OsLocked => Self::OsScreenLock,
            Session::Sleep => Self::OsSleep,
            Session::SleepJump => Self::SleepJump,
            Session::Quit => Self::Shutdown,
            Session::Explicit | Session::AccountReset | Session::Purge => Self::Manual,
        }
    }
}

impl From<LockReason> for LockReasonDto {
    fn from(reason: LockReason) -> Self {
        match reason {
            LockReason::Manual => Self::Manual,
            LockReason::IdleTimeout => Self::IdleTimeout,
            LockReason::SleepJump => Self::SleepJump,
            LockReason::OsSleep => Self::OsSleep,
            LockReason::OsScreenLock => Self::OsScreenLock,
            LockReason::Shutdown => Self::Shutdown,
        }
    }
}

/// Platform protector options displayed on the unlock screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProtectorKind {
    /// Master passphrase (Argon2id).
    Passphrase,
    /// macOS Touch ID / Keychain.
    TouchId,
    /// Windows DPAPI bound to the current Windows account. It asks for no
    /// Windows Hello or other user-presence check, so any process running as
    /// that user can unwrap the keyring. Older builds called it
    /// `windowsHello`, which is still accepted.
    #[serde(alias = "windowsHello")]
    WindowsDpapi,
    /// Linux Freedesktop Secret Service.
    SecretService,
    /// Hardware FIDO2 `hmac-secret` token.
    Fido2,
}

/// Non-secret profile summary for the multi-account switcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileSummaryDto {
    /// Account DID (`did:plc:...` or `did:web:...`).
    pub did: String,
    /// Human-readable label (`Personal`, `Work`, `Family`, ...).
    pub label: String,
    /// Optional handle / identifier from session config.
    pub handle: Option<String>,
    /// Device lifecycle state (`fresh`, `pairing`, `active`, `revoked`).
    pub state: String,
    /// Enrolled device ID, if any.
    pub device_id: Option<String>,
    /// Whether this profile is currently active.
    pub active: bool,
    /// Whether a PDS session is stored.
    pub has_session: bool,
}

/// Desktop status payload safe for `WebView` JS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct DesktopStatusDto {
    /// Whether the keyring/engine is currently unlocked.
    pub unlocked: bool,
    /// Active account DID when unlocked.
    pub active_did: Option<String>,
    /// Active profile label (`Personal`, `Work`, ...).
    pub active_label: Option<String>,
    /// Number of profiles in keyring.
    pub profile_count: usize,
    /// Non-secret profile summaries.
    pub profiles: Vec<ProfileSummaryDto>,
    /// Configured idle auto-lock TTL in seconds.
    pub idle_ttl_secs: u64,
    /// Approximate remaining seconds before auto-lock.
    pub idle_remaining_secs: Option<u64>,
    /// Last lock reason, if any.
    pub last_lock_reason: Option<LockReasonDto>,
    /// Active paired Native Messaging extension sessions.
    pub paired_nmh_sessions: usize,
    /// Available unlock protectors for this host OS.
    pub available_protectors: Vec<ProtectorKind>,
    /// Clipboard concealed clear timeout in seconds.
    pub clipboard_clear_secs: u64,
    /// Number of pending Authorization Host requests.
    pub pending_auth_count: usize,
    /// Agent socket path.
    pub socket_path: String,
    /// Whether a local keyring exists on disk (or in active backend).
    pub keyring_exists: bool,
    /// Keyring protection scheme identifier, if sealed.
    pub sealed_scheme: Option<String>,
}

/// Unlock input sent once from UI to Rust backend.
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UnlockInput {
    /// Unlock using passphrase (Argon2id inside Rust).
    Passphrase {
        /// Keyring passphrase, wiped on drop.
        passphrase: String,
    },
    /// Unlock using an OS/hardware `KeyProtector` (`Touch ID`, Windows DPAPI,
    /// `Secret Service`, `FIDO2`).
    SystemProtector {
        /// Selected protector option.
        protector: ProtectorKind,
    },
}

impl Zeroize for UnlockInput {
    fn zeroize(&mut self) {
        if let Self::Passphrase { passphrase } = self {
            passphrase.zeroize();
        }
    }
}

impl Drop for UnlockInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for UnlockInput {}

impl std::fmt::Debug for UnlockInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Passphrase { .. } => f.write_str("UnlockInput::Passphrase([REDACTED])"),
            Self::SystemProtector { protector } => f
                .debug_struct("UnlockInput::SystemProtector")
                .field("protector", protector)
                .finish(),
        }
    }
}

/// Fresh proof that the user is present, for an operation that exports
/// secrets or acts for the whole account. A Secret Service, DPAPI or
/// Keychain protector releases the keyring key without proving anyone is
/// there, so it is never a re-authentication: the user types the
/// keyring's passphrase, or verifies with the account's hardware security
/// key.
#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ReauthInput {
    /// The keyring's passphrase. Counts against the wrong-secret limit.
    Passphrase {
        /// The passphrase, wiped on drop.
        passphrase: String,
    },
    /// A fresh FIDO2 user-verified assertion from the account's hardware
    /// security key.
    HardwareKey,
}

impl Zeroize for ReauthInput {
    fn zeroize(&mut self) {
        if let Self::Passphrase { passphrase } = self {
            passphrase.zeroize();
        }
    }
}

impl Drop for ReauthInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ReauthInput {}

impl std::fmt::Debug for ReauthInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Passphrase { .. } => f.write_str("ReauthInput::Passphrase([REDACTED])"),
            Self::HardwareKey => f.write_str("ReauthInput::HardwareKey"),
        }
    }
}

/// Non-secret summary of a vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSummaryDto {
    /// Canonical `at:space/...` reference.
    pub vault: String,
    /// Decrypted vault name.
    pub name: String,
    /// Current verified epoch.
    pub epoch: u64,
    /// Account's role in this vault (`owner`, `writer`, `reader`).
    pub role: Option<String>,
    /// Active user item count.
    pub item_count: usize,
    /// Trashed item count.
    pub trashed_count: usize,
    /// Archived item count.
    pub archived_count: usize,
    /// Items with concurrent write conflicts.
    pub conflict_count: usize,
    /// Expired time-limited member grants.
    pub expired_grant_count: usize,
    /// Revoked member device alerts needing rotation.
    pub revocation_alert_count: usize,
    /// Whether a CUE config module exists.
    pub has_config: bool,
    /// Non-fatal verification warnings.
    pub warnings: Vec<String>,
}

/// Non-secret item summary returned in listings and Spotlight search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ItemSummaryDto {
    /// Vault holding this item.
    pub vault: String,
    /// Decrypted vault display name.
    pub vault_name: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name.
    pub name: String,
    /// CUE item type (`#Login`, `#Database`, ...).
    pub kind: String,
    /// Tags.
    pub tags: Vec<String>,
    /// Associated URLs.
    pub urls: Vec<String>,
    /// Favourite flag.
    pub favorite: bool,
    /// Archived flag.
    pub archived: bool,
    /// Trashed flag.
    pub trashed: bool,
    /// Whether the item holds a TOTP secret.
    pub has_totp: bool,
    /// Whether the item is or carries a passkey.
    pub has_passkey: bool,
    /// Whether the item needs secret rotation.
    pub needs_rotation: bool,
    /// Number of encrypted attachments.
    pub attachment_count: usize,
    /// Number of competing concurrent conflict branches.
    pub conflict_count: usize,
    /// Last updated timestamp (Unix seconds).
    pub updated_at: u64,
    /// Created timestamp (Unix seconds).
    pub created_at: u64,
    /// Trashed timestamp (Unix seconds), if in Trash.
    pub deleted_at: Option<u64>,
    /// Optional relevance score when returned by Spotlight fuzzy search.
    pub score: Option<u32>,
}

/// One field of an actively viewed item.
///
/// Secret fields always arrive with `secret: true`, `value: None`, and a
/// masked placeholder until `reveal_item_field` is invoked for that field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ItemFieldDto {
    /// Field key (e.g. `username`, `password`, `url`).
    pub key: String,
    /// Cleartext value only when `secret == false`.
    pub value: Option<String>,
    /// Masked placeholder (e.g. `••••••••••••`) when `secret == true`.
    pub masked_preview: Option<String>,
    /// Whether this field is secret/concealed.
    pub secret: bool,
    /// Whether this field was derived by CUE (read-only).
    pub derived: bool,
    /// Whether the editor should use a multiline textarea.
    pub multiline: bool,
    /// Whether the CUE schema requires this field.
    pub required: bool,
    /// Optional field format hint.
    pub hint: Option<String>,
    /// Whether the field holds a non-empty value.
    pub has_value: bool,
    /// Character length of the underlying value.
    pub value_len: usize,
}

/// One custom section field with masking metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFieldDto {
    /// Field label.
    pub label: String,
    /// Cleartext value only when `secret == false`.
    pub value: Option<String>,
    /// Masked preview when `secret == true`.
    pub masked_preview: Option<String>,
    /// Custom field display kind.
    pub kind: CustomFieldKind,
    /// Whether this custom field is masked, as
    /// [`fields::is_secret_custom_field`] rules.
    pub secret: bool,
    /// Whether the field is non-empty.
    pub has_value: bool,
    /// Length of the field value.
    pub value_len: usize,
}

/// Titled custom section for an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomSectionDto {
    /// Section heading.
    pub title: String,
    /// Custom fields.
    pub fields: Vec<CustomFieldDto>,
}

/// Public passkey metadata attached to a `#Login` or standalone `#Passkey`.
/// Private keys are never included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeySummaryDto {
    /// Relying Party domain.
    pub rp_id: String,
    /// Optional Relying Party display name.
    pub rp_name: Option<String>,
    /// Account username (`user.name`).
    pub user_name: String,
    /// Optional display name.
    pub user_display_name: Option<String>,
    /// Base64url credential ID.
    pub credential_id_b64: String,
    /// Signature algorithm (`ES256`, `EdDSA`, `RS256`).
    pub algorithm: String,
    /// Signature counter.
    pub sign_count: u32,
    /// Backup eligibility (`BE`).
    pub backup_eligible: bool,
    /// Synced backup state (`BS`).
    pub backed_up: bool,
    /// Creation timestamp.
    pub created_at: u64,
    /// Last updated timestamp.
    pub updated_at: u64,
}

/// Encrypted file attachment metadata (`blobKey` is never sent to JS).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMetaDto {
    /// Blob record ID.
    pub blob_id: String,
    /// Original filename.
    pub filename: String,
    /// Media type.
    pub mime_type: String,
    /// Plaintext byte length.
    pub size_bytes: u64,
    /// Hex prefix of ciphertext SHA-256 for verification display.
    pub sha256_prefix: String,
}

/// An attachment saved to disk by the backend, which chose where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAttachmentDto {
    /// Metadata of the attachment that was saved.
    pub attachment: AttachmentMetaDto,
    /// Path of the new `0600` file inside Dern's private downloads directory.
    pub saved_path: String,
}

/// A folder in Dern's home where the backend saves files for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SavedFilesFolderDto {
    /// Decrypted attachments saved by `download_attachment`.
    Downloads,
    /// Encrypted archives written by `export_dern_backup`.
    Backups,
}

/// Live RFC 6238 TOTP code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpDto {
    /// Generated decimal code.
    pub code: String,
    /// Period in seconds (typically 30).
    pub period: u64,
    /// Remaining seconds before rollover.
    pub remaining: u64,
}

/// Detailed view of the currently selected item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ItemDetailDto {
    /// Vault reference.
    pub vault: String,
    /// Vault display name.
    pub vault_name: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name.
    pub name: String,
    /// CUE item type.
    pub kind: String,
    /// Version number.
    pub version: u64,
    /// Schema fields (secrets masked).
    pub fields: Vec<ItemFieldDto>,
    /// CUE-derived read-only fields (with secrets redacted).
    pub derived_fields: Vec<ItemFieldDto>,
    /// Free-text notes.
    pub notes: Option<String>,
    /// Tags.
    pub tags: Vec<String>,
    /// Favourite flag.
    pub favorite: bool,
    /// Archived flag.
    pub archived: bool,
    /// Trashed flag.
    pub trashed: bool,
    /// Whether this item is flagged for rotation.
    pub needs_rotation: bool,
    /// Multi-URL autofill bindings.
    pub urls: Vec<UrlBinding>,
    /// Custom sections (secrets masked).
    pub sections: Vec<CustomSectionDto>,
    /// Public passkey metadata (`privateKey` excluded).
    pub passkeys: Vec<PasskeySummaryDto>,
    /// Attachment metadata (`blobKey` excluded).
    pub attachments: Vec<AttachmentMetaDto>,
    /// Live TOTP code if item carries a TOTP secret.
    pub live_totp: Option<TotpDto>,
    /// Whether concurrent conflict branches exist.
    pub has_conflicts: bool,
    /// Created timestamp.
    pub created_at: u64,
    /// Updated timestamp.
    pub updated_at: u64,
    /// Deleted timestamp, if trashed.
    pub deleted_at: Option<u64>,
}

/// Single revealed field returned only on explicit user reveal of an actively
/// viewed item.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct RevealedFieldDto {
    /// Vault reference.
    pub vault: String,
    /// Item identifier.
    pub item_id: String,
    /// Field scope (`"field"`, `"derived"` or `"section:<section>:<field>"`, by
    /// position).
    pub scope: String,
    /// Field key or label.
    pub key: String,
    /// Revealed value for active display only.
    pub value: String,
}

impl std::fmt::Debug for RevealedFieldDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RevealedFieldDto")
            .field("vault", &self.vault)
            .field("item_id", &self.item_id)
            .field("scope", &self.scope)
            .field("key", &self.key)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

/// Field-level difference between two item versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldDiffDto {
    /// Field key or metadata attribute (`name`, `notes`, `tags`, ...).
    pub key: String,
    /// Change classification: `added`, `removed`, or `modified`.
    pub change: String,
    /// Whether this field contains secret data.
    pub secret: bool,
    /// Previous preview (masked if `secret`).
    pub old_preview: Option<String>,
    /// New preview (masked if `secret`).
    pub new_preview: Option<String>,
}

/// Historical verified item version with diff summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ItemVersionDto {
    /// Version number.
    pub version: u64,
    /// Encryption epoch.
    pub epoch: u64,
    /// Record digest hex.
    pub digest_hex: String,
    /// Author account DID.
    pub author_did: String,
    /// Author device ID.
    pub author_device: String,
    /// Creation timestamp.
    pub created_at: u64,
    /// Item name at this version.
    pub name: String,
    /// Item type at this version.
    pub kind: String,
    /// Archived state at this version.
    pub archived: bool,
    /// Trashed state at this version.
    pub trashed: bool,
    /// Favourite state at this version.
    pub favorite: bool,
    /// Diffs relative to the preceding version.
    pub diffs: Vec<FieldDiffDto>,
}

/// One competing branch of an item conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictBranchDto {
    /// Record digest hex (used to select branch on resolution).
    pub digest_hex: String,
    /// Version number.
    pub version: u64,
    /// Epoch.
    pub epoch: u64,
    /// Author DID.
    pub author_did: String,
    /// Author device ID.
    pub author_device: String,
    /// Timestamp.
    pub created_at: u64,
    /// Name.
    pub name: String,
    /// Kind.
    pub kind: String,
    /// Masked fields.
    pub fields: Vec<ItemFieldDto>,
    /// Notes.
    pub notes: Option<String>,
    /// Whether this branch is the deterministic winner.
    pub is_winner: bool,
}

/// Competing concurrent branches for one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemConflictDto {
    /// Vault reference.
    pub vault: String,
    /// Item identifier.
    pub item_id: String,
    /// Item name.
    pub item_name: String,
    /// Winning branch currently in `latest`.
    pub winner: ConflictBranchDto,
    /// Competing branches.
    pub branches: Vec<ConflictBranchDto>,
}

/// Editor field specification derived from CUE schema / core types.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct FieldSpecDto {
    /// Field key.
    pub key: String,
    /// Required by CUE schema.
    pub required: bool,
    /// Secret field (masked).
    pub secret: bool,
    /// Multiline field.
    pub multiline: bool,
    /// Format hint.
    pub hint: Option<String>,
}

/// Item type schema metadata for editors and CUE Studio.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemTypeSpecDto {
    /// CUE definition name (e.g. `#Login`).
    pub kind: String,
    /// Human-readable description.
    pub description: String,
    /// Fields defined on this type.
    pub fields: Vec<FieldSpecDto>,
    /// Whether arbitrary extra fields are allowed (e.g. `#Env`).
    pub open: bool,
}

/// The item, and the version of it, that an edit was made from.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRevisionInput {
    /// Stable item identifier.
    pub item_id: String,
    /// Version shown in the editor.
    pub version: u64,
}

/// Input payload for creating or updating an item.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutItemInput {
    /// The item being edited, or `None` for a new item.
    #[serde(default)]
    pub replaces: Option<ItemRevisionInput>,
    /// Vault reference or name.
    pub vault: String,
    /// Item display name.
    pub name: String,
    /// CUE item type (`#Login`, `#Database`, ...).
    pub kind: String,
    /// Key-value fields.
    pub fields: BTreeMap<String, String>,
    /// Optional notes.
    pub notes: Option<String>,
    /// Tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Favourite flag.
    #[serde(default)]
    pub favorite: bool,
    /// Archived flag.
    #[serde(default)]
    pub archived: bool,
    /// Multi-URL bindings.
    #[serde(default)]
    pub urls: Vec<UrlBinding>,
    /// Custom sections.
    #[serde(default)]
    pub sections: Vec<PutSectionInput>,
}

impl Zeroize for PutItemInput {
    fn zeroize(&mut self) {
        self.vault.zeroize();
        self.name.zeroize();
        self.kind.zeroize();
        while let Some((mut k, mut v)) = self.fields.pop_first() {
            k.zeroize();
            v.zeroize();
        }
        self.notes.zeroize();
        for t in &mut self.tags {
            t.zeroize();
        }
        self.tags.clear();
        self.sections.clear();
    }
}

impl Drop for PutItemInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PutItemInput {}

/// Input payload for one custom section on save.
#[derive(Clone, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct PutSectionInput {
    /// Section heading.
    pub title: String,
    /// Custom fields.
    pub fields: Vec<PutCustomFieldInput>,
}

/// Where a custom field stands in [`ItemDetailDto::sections`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomFieldPosition {
    /// Index of the section.
    pub section: usize,
    /// Index of the field in the section.
    pub field: usize,
}

/// Input payload for one custom field on save.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutCustomFieldInput {
    /// Field label.
    pub label: String,
    /// Field value, unused when `preserved_from` is set.
    pub value: String,
    /// Display kind.
    pub kind: CustomFieldKind,
    /// The masked field left untouched, by its place in the edited version:
    /// neither its label nor its section's title has to be unique or stay
    /// the same.
    #[serde(default)]
    pub preserved_from: Option<CustomFieldPosition>,
}

impl Zeroize for PutCustomFieldInput {
    fn zeroize(&mut self) {
        self.label.zeroize();
        self.value.zeroize();
    }
}

impl Drop for PutCustomFieldInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PutCustomFieldInput {}

/// Line-level diff between local and remote CUE config files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFileDiffDto {
    /// Relative path inside CUE module (`vault.cue`, `types.cue`, ...).
    pub path: String,
    /// Status: `added`, `removed`, `modified`, `unchanged`.
    pub status: String,
    /// Draft/local file contents.
    pub local_content: Option<String>,
    /// Remote vault config file contents.
    pub remote_content: Option<String>,
}

/// Vault CUE config module and diff state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultConfigDto {
    /// Vault reference.
    pub vault: String,
    /// Vault display name.
    pub vault_name: String,
    /// Current remote config version (`0` if unconfigured).
    pub remote_version: u64,
    /// Pulled baseline version.
    pub pulled_version: Option<u64>,
    /// Files in the CUE module.
    pub files: BTreeMap<String, String>,
    /// Diff against remote config.
    pub diffs: Vec<ConfigFileDiffDto>,
}

/// Live CUE evaluation preview with derived fields and redacted secret values.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CueEvalPreviewDto {
    /// Whether the config module and items evaluate cleanly.
    pub valid: bool,
    /// Validation or CUE compilation errors.
    pub errors: Vec<String>,
    /// Quarantine or evaluation warnings.
    pub warnings: Vec<String>,
    /// Evaluated items (including derived fields like `#Database.url` with
    /// secret substrings masked).
    pub evaluated_items: BTreeMap<String, serde_json::Value>,
    /// Evaluated `env` export preview (names and redacted/safe values).
    pub env_vars: BTreeMap<String, String>,
}

/// Vault member info.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberDto {
    /// Member DID.
    pub did: String,
    /// Role (`owner`, `writer`, `reader`).
    pub role: String,
    /// Optional grant expiry timestamp (Unix seconds).
    pub expires_at: Option<u64>,
    /// Whether grant has expired.
    pub expired: bool,
    /// Whether root key has been confirmed in trust store.
    pub confirmed: bool,
    /// Published or pinned root fingerprint.
    pub fingerprint: Option<String>,
    /// Whether this entry is the signed-in account.
    pub is_self: bool,
}

/// Out-of-band account fingerprint check result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountCheckDto {
    /// Resolved DID.
    pub did: String,
    /// Root key SHA-256 fingerprint.
    pub fingerprint: String,
    /// Whether already pinned in trust store.
    pub confirmed: bool,
}

/// Device node in the vouch hierarchy tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct DeviceTreeNodeDto {
    /// Device ID.
    pub device_id: String,
    /// Human-readable device name.
    pub name: String,
    /// Device kind (`full` or `machine`).
    pub kind: String,
    /// Vouching issuer device ID (`None` if root-certified).
    pub issuer: Option<String>,
    /// Whether this node is the current desktop device.
    pub is_current_device: bool,
    /// Whether this device is already revoked.
    pub revoked: bool,
    /// Direct child device IDs vouched for by this device.
    pub children: Vec<String>,
    /// All transitive descendant device IDs that will be cascade-revoked if
    /// this device is revoked.
    pub cascade_revoke_ids: Vec<String>,
    /// Whether revoking this device would also revoke the current device.
    pub would_revoke_self: bool,
}

/// Complete device vouch tree for the signed-in account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceTreeDto {
    /// Account DID.
    pub did: String,
    /// Root key fingerprint.
    pub root_fingerprint: String,
    /// Nodes ordered from root-certified to vouched descendants.
    pub nodes: Vec<DeviceTreeNodeDto>,
    /// Revoked device IDs without active certificates.
    pub revoked_ids: Vec<String>,
}

/// Interactive QR device pairing session state (Sponsor or Joiner).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSessionDto {
    /// Unique pairing session ID.
    pub session_id: String,
    /// Mode: `"sponsor"` or `"joiner"`.
    pub mode: String,
    /// FSM state (`AwaitingHello`, `AwaitingChallenge`, `AwaitingApproval`,
    /// `AwaitingWelcome`, `Done`, `Failed`).
    pub state: String,
    /// `dernpair:...` ticket string (when generated by this side).
    pub ticket: Option<String>,
    /// The ticket as a QR code, for the UI to draw natively.
    pub qr: Option<QrMatrixDto>,
    /// 8-digit SAS verification string (`XXXX XXXX`).
    pub sas_code: Option<String>,
    /// Peer device name (on Sponsor).
    pub peer_device_name: Option<String>,
    /// Peer device kind (`full` | `machine`).
    pub peer_device_kind: Option<String>,
    /// Peer device ID (on Sponsor).
    pub peer_device_id: Option<String>,
    /// Error message if failed.
    pub error: Option<String>,
}

/// A QR code as a square of modules, without the quiet zone. The UI draws
/// it itself, so no markup crosses from the backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrMatrixDto {
    /// Modules on each side.
    pub width: usize,
    /// `width * width` modules, row by row from the top left; `true` is dark.
    pub modules: Vec<bool>,
}

impl QrMatrixDto {
    /// Whether the module at `column` and `row` is dark. Outside the code
    /// is light.
    #[must_use]
    pub fn is_dark(&self, column: usize, row: usize) -> bool {
        column < self.width
            && row < self.width
            && self
                .modules
                .get(row * self.width + column)
                .copied()
                .unwrap_or(false)
    }
}

/// Concealed clipboard status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardStatusDto {
    /// Whether a concealed secret digest is currently tracked.
    pub active: bool,
    /// Seconds remaining before auto-clear.
    pub remaining_secs: u64,
    /// Monotonic clipboard generation counter.
    pub generation: u64,
}

/// Authorization Host request category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApprovalKindDto {
    /// Browser extension E2E Native Messaging 6-digit SAS pairing.
    NmhPairing,
    /// `WebAuthn` Passkey creation (`UV=1`).
    CreatePasskey,
    /// `WebAuthn` Passkey assertion (`UV=1`).
    AssertPasskey,
    /// CLI daemon unlock prompt.
    CliUnlock,
    /// SSH agent signing request.
    SshSign,
}

impl From<ActionKind> for ApprovalKindDto {
    fn from(kind: ActionKind) -> Self {
        match kind {
            ActionKind::Unlock | ActionKind::ReadSecret | ActionKind::WriteItem => Self::CliUnlock,
            ActionKind::CreatePasskey => Self::CreatePasskey,
            ActionKind::AssertPasskey => Self::AssertPasskey,
            ActionKind::NmhPairing => Self::NmhPairing,
            ActionKind::SshSign => Self::SshSign,
        }
    }
}

/// Pending or resolved authorization request shown in the Authorization Host UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequestDto {
    /// Request identifier.
    pub id: String,
    /// Request kind.
    pub kind: ApprovalKindDto,
    /// Human-readable description.
    pub summary: String,
    /// Browser extension or relying party origin.
    pub origin: Option<String>,
    /// `WebAuthn` Relying Party ID.
    pub rp_id: Option<String>,
    /// `WebAuthn` account username.
    pub user_name: Option<String>,
    /// Target vault.
    pub vault: Option<String>,
    /// Target item or NMH session ID.
    pub item: Option<String>,
    /// 6-digit SAS code for NMH pairing.
    pub sas_code: Option<String>,
    /// Calling peer process name (CLI / SSH client).
    pub peer_process: Option<String>,
    /// Calling peer PID.
    pub peer_pid: Option<u32>,
    /// SSH key ID / fingerprint.
    pub key_id: Option<String>,
    /// SSHSIG namespace.
    pub ssh_namespace: Option<String>,
    /// Whether `UV=1` user verification is required.
    pub uv_required: bool,
    /// Unix creation timestamp.
    pub created_at: u64,
    /// Current status: `"pending"`, `"approved"`, or `"denied"`.
    pub status: String,
}

/// Coordinates interactive authorization prompts between `dern-agent` /
/// `WebAuthn` / CLI / SSH callers and the Desktop UI.
pub struct ApprovalCoordinator {
    inner: Mutex<ApprovalQueueState>,
}

type ApprovalHook = Arc<dyn Fn(&ApprovalRequestDto) + Send + Sync>;

struct ApprovalQueueState {
    next_id: u64,
    requests: Vec<ApprovalRequestDto>,
    waiters: BTreeMap<String, oneshot::Sender<bool>>,
    on_new_request: Option<ApprovalHook>,
}

impl Default for ApprovalCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl ApprovalCoordinator {
    /// Creates an empty [`ApprovalCoordinator`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ApprovalQueueState {
                next_id: 1,
                requests: Vec::new(),
                waiters: BTreeMap::new(),
                on_new_request: None,
            }),
        }
    }

    /// Registers an optional notification hook when a new prompt enters the queue.
    pub fn set_notifier(&self, hook: ApprovalHook) {
        self.inner.lock().expect("lock").on_new_request = Some(hook);
    }

    /// Enqueues a prompt that does not block a Rust caller (or when callers poll).
    pub fn push_prompt(&self, mut req: ApprovalRequestDto) -> ApprovalRequestDto {
        let mut guard = self.inner.lock().expect("lock");
        if req.id.is_empty() {
            req.id = format!("auth-{}", guard.next_id);
            guard.next_id += 1;
        }
        "pending".clone_into(&mut req.status);
        guard.requests.push(req.clone());
        if let Some(cb) = guard.on_new_request.as_ref() {
            cb(&req);
        }
        req
    }

    /// Enqueues an interactive prompt and returns `(dto, rx)` for async waiters.
    pub fn enqueue_interactive(
        &self,
        mut req: ApprovalRequestDto,
    ) -> (ApprovalRequestDto, oneshot::Receiver<bool>) {
        let (tx, rx) = oneshot::channel();
        let mut guard = self.inner.lock().expect("lock");
        if req.id.is_empty() {
            req.id = format!("auth-{}", guard.next_id);
            guard.next_id += 1;
        }
        "pending".clone_into(&mut req.status);
        guard.waiters.insert(req.id.clone(), tx);
        guard.requests.push(req.clone());
        if let Some(cb) = guard.on_new_request.as_ref() {
            cb(&req);
        }
        (req, rx)
    }

    /// Lists all pending and recent authorization requests (newest first).
    #[must_use]
    pub fn list(&self) -> Vec<ApprovalRequestDto> {
        let mut out = self.inner.lock().expect("lock").requests.clone();
        out.reverse();
        out
    }

    /// Count of currently pending authorization requests.
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.inner
            .lock()
            .expect("lock")
            .requests
            .iter()
            .filter(|r| r.status == "pending")
            .count()
    }

    /// Denies every still-pending authorization request and wakes any waiters
    /// with `false` (called on lock / teardown).
    pub fn cancel_all_pending(&self) {
        let mut guard = self.inner.lock().expect("lock");
        let mut pending_ids = Vec::new();
        for req in &mut guard.requests {
            if req.status == "pending" {
                "denied".clone_into(&mut req.status);
                pending_ids.push(req.id.clone());
            }
        }
        for id in pending_ids {
            if let Some(tx) = guard.waiters.remove(&id) {
                let _ = tx.send(false);
            }
        }
        let waiters = std::mem::take(&mut guard.waiters);
        for (_, tx) in waiters {
            let _ = tx.send(false);
        }
    }

    /// Resolves a pending request by ID, waking any waiting caller.
    pub fn resolve(
        &self,
        id: &str,
        approved: bool,
        confirm_code: Option<&str>,
    ) -> Result<ApprovalRequestDto> {
        let mut guard = self.inner.lock().expect("lock");
        let idx = guard
            .requests
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| DesktopError::NotFound(format!("approval request {id}")))?;
        if guard.requests[idx].status != "pending" {
            return Err(DesktopError::InvalidInput(format!(
                "approval request {id} is already {}",
                guard.requests[idx].status
            )));
        }
        if approved && guard.requests[idx].kind == ApprovalKindDto::NmhPairing {
            // The code the browser shows proves that this request is that
            // browser's, so an approval without it is refused.
            let expected = guard.requests[idx].sas_code.as_deref().map(str::trim);
            let given = confirm_code.map_or("", str::trim);
            if given.is_empty() {
                return Err(DesktopError::Unauthorized(
                    "type the 6-digit code the browser extension shows".into(),
                ));
            }
            if expected != Some(given) {
                return Err(DesktopError::Unauthorized(
                    "6-digit SAS pairing confirmation code mismatch".into(),
                ));
            }
        }
        guard.requests[idx].status = if approved {
            "approved".to_owned()
        } else {
            "denied".to_owned()
        };
        let updated = guard.requests[idx].clone();
        if let Some(tx) = guard.waiters.remove(id) {
            let _ = tx.send(approved);
        }
        Ok(updated)
    }
}

#[async_trait]
impl ApprovalHandler for ApprovalCoordinator {
    async fn approve(
        &self,
        action: ActionKind,
        summary: &str,
        origin: Option<&str>,
        vault: Option<&str>,
        item: Option<&str>,
        confirm_code: Option<&str>,
    ) -> dern_agent::Result<bool> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let kind = ApprovalKindDto::from(action);
        let uv_required = matches!(
            action,
            ActionKind::CreatePasskey | ActionKind::AssertPasskey | ActionKind::SshSign
        );
        let prompt = ApprovalRequestDto {
            id: String::new(),
            kind,
            summary: summary.to_owned(),
            origin: origin.map(str::to_owned),
            rp_id: None,
            user_name: None,
            vault: vault.map(str::to_owned),
            item: item.map(str::to_owned),
            sas_code: confirm_code.map(str::to_owned),
            peer_process: None,
            peer_pid: None,
            key_id: None,
            ssh_namespace: None,
            uv_required,
            created_at: now,
            status: "pending".to_owned(),
        };
        let (_dto, rx) = self.enqueue_interactive(prompt);
        Ok(rx.await.unwrap_or(false))
    }
}

/// Whether the field `key` of an item of type `kind`, about which nothing
/// else is known, is secret. The rule is `dern-session`'s and defaults to
/// secret: only a short allowlist of descriptive keys is shown in clear.
#[must_use]
pub fn is_secret_field_key(kind: &str, key: &str) -> bool {
    fields::is_secret_field(kind, key, FieldSpecification::Unknown)
}

/// Whether the field may never be revealed or copied at all: a passkey's
/// private key never crosses to a UI.
#[must_use]
pub fn is_unrevealable_field(kind: &str, key: &str) -> bool {
    fields::is_unrevealable(kind, key)
}

/// Masks a secret string to a length-preserving bullet placeholder (clamped to
/// 8..=16 bullets so exact password length isn't leaked visually either).
#[must_use]
pub fn mask_secret_preview(value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        "••••••••••••".to_owned()
    }
}

/// Redacts any secret field substrings inside evaluated CUE JSON values (such
/// as `#Database.url` password components or `#Env` secret values).
#[must_use]
pub fn redact_evaluated_value(
    value: &serde_json::Value,
    secret_values: &BTreeSet<String>,
    kind: &str,
) -> serde_json::Value {
    redact_evaluated_value_with_specs(value, secret_values, kind, &BTreeSet::new(), true)
}

/// Redacts secret fields and secret substrings inside evaluated CUE JSON
/// values using declared secret field names and `open` type semantics from
/// [`VaultConfig`].
#[must_use]
pub fn redact_evaluated_value_with_specs(
    value: &serde_json::Value,
    secret_values: &BTreeSet<String>,
    kind: &str,
    declared_secrets: &BTreeSet<String>,
    open_type: bool,
) -> serde_json::Value {
    match value {
        serde_json::Value::String(s) => {
            let mut out = s.clone();
            let mut sorted: Vec<&String> = secret_values.iter().filter(|v| !v.is_empty()).collect();
            sorted.sort_by_key(|v| std::cmp::Reverse(v.len()));
            for secret in sorted {
                if out.contains(secret.as_str()) {
                    out = out.replace(secret.as_str(), "••••••••");
                }
            }
            serde_json::Value::String(out)
        }
        serde_json::Value::Array(arr) => serde_json::Value::Array(
            arr.iter()
                .map(|elem| {
                    redact_evaluated_value_with_specs(
                        elem,
                        secret_values,
                        kind,
                        declared_secrets,
                        open_type,
                    )
                })
                .collect(),
        ),
        serde_json::Value::Object(map) => {
            let mut next = serde_json::Map::new();
            for (k, v) in map {
                let spec = if declared_secrets.contains(k.as_str()) {
                    FieldSpecification::Declared {
                        secret: true,
                        derived: false,
                    }
                } else if open_type {
                    FieldSpecification::Open
                } else {
                    FieldSpecification::Unknown
                };
                let is_sec = fields::is_secret_field(kind, k, spec) || is_secret_field_key(kind, k);
                let has_content = match v {
                    serde_json::Value::Null => false,
                    serde_json::Value::String(s) => !s.is_empty(),
                    _ => true,
                };
                if is_sec && has_content {
                    next.insert(
                        k.clone(),
                        serde_json::Value::String("••••••••••••".to_owned()),
                    );
                    continue;
                }
                next.insert(
                    k.clone(),
                    redact_evaluated_value_with_specs(
                        v,
                        secret_values,
                        kind,
                        declared_secrets,
                        open_type,
                    ),
                );
            }
            serde_json::Value::Object(next)
        }
        other => other.clone(),
    }
}

/// Aggregate counts and security health score (`0..=100`) returned by Watchtower.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerSummaryDto {
    /// Overall security health score from `0` (critical risk) to `100` (clean).
    pub overall_score: u8,
    /// Total non-internal items audited.
    pub total_items_audited: usize,
    /// Total password fields audited.
    pub total_passwords_audited: usize,
    /// Breached passwords detected via k-Anonymity HIBP.
    pub breached_passwords: usize,
    /// `true` when HIBP breach check was disabled or offline.
    pub hibp_unavailable: bool,
    /// Weak passwords flagged by the local scorer.
    pub weak_passwords: usize,
    /// Reused passwords across items or vaults.
    pub reused_passwords: usize,
    /// Insecure `http://`-only or missing-HTTPS URLs.
    pub insecure_urls: usize,
    /// Items on `2fa.directory` services lacking TOTP.
    pub missing_two_factor: usize,
    /// Items on `passkeys.directory` services lacking a passkey.
    pub passkey_upgrades: usize,
    /// Items flagged `needs_rotation`.
    pub needs_rotation: usize,
    /// Expired or soon-to-expire (`<= 30d`) cards, passports, or licences.
    pub expired_or_expiring_documents: usize,
    /// Expired shared-vault member TTL grants awaiting sweep.
    pub expired_vault_grants: usize,
    /// Revoked member device alerts awaiting vault key rotation.
    pub revocation_alerts: usize,
    /// Shared-vault members lacking a pinned root fingerprint.
    pub unconfirmed_members: usize,
    /// OAuth sessions expiring soon or needing re-authentication.
    pub expiring_oauth_sessions: usize,
    /// Findings suppressed by synced `AccountIndex::watchtower_dismissals`.
    pub dismissed_count: usize,
}

/// Non-secret item reference inside a reused-password Watchtower finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerRelatedItemDto {
    /// Vault `at:space/...` reference.
    pub vault: String,
    /// Vault display name.
    pub vault_name: String,
    /// Item identifier.
    pub item_id: String,
    /// Item display name.
    pub item_name: String,
}

/// One actionable non-secret Watchtower finding (never exposes plaintext secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerFindingDto {
    /// Deterministic dismissal identifier synced via `AccountIndex`.
    pub dismissal_id: String,
    /// Category (`breachedPassword`, `weakPassword`, `reusedPassword`, etc.).
    pub category: String,
    /// Severity (`critical`, `high`, `medium`, `low`, `info`).
    pub severity: String,
    /// Short finding heading.
    pub title: String,
    /// Detailed non-secret explanation.
    pub detail: String,
    /// Recommended remediation action.
    pub recommendation: String,
    /// Vault reference, if item/vault scoped.
    pub vault: Option<String>,
    /// Vault display name, if item/vault scoped.
    pub vault_name: Option<String>,
    /// Item identifier, if item scoped.
    pub item_id: Option<String>,
    /// Item display name, if item scoped.
    pub item_name: Option<String>,
    /// Item type (`#Login`, `#CreditCard`, ...), if item scoped.
    pub item_kind: Option<String>,
    /// Non-secret masked item hint (e.g. `username · ••••••••••••`).
    pub masked_hint: Option<String>,
    /// Account DID subject, if member/session scoped.
    pub subject_did: Option<String>,
    /// Matched domain for 2FA/passkey/URL findings.
    pub service_domain: Option<String>,
    /// Documentation URL for 2FA/passkey setup.
    pub documentation_url: Option<String>,
    /// HIBP breach count when breached.
    pub breach_count: Option<u64>,
    /// Expiry Unix timestamp in seconds when applicable.
    pub expires_at: Option<u64>,
    /// Ephemeral reuse group index.
    pub reuse_group: Option<u32>,
    /// Peer items sharing the same reused password.
    pub related_items: Vec<WatchtowerRelatedItemDto>,
}

/// Complete Watchtower audit report safe for `WebView` display.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerReportDto {
    /// Audit timestamp in Unix seconds.
    pub audited_at: u64,
    /// Aggregate summary counts and health score.
    pub summary: WatchtowerSummaryDto,
    /// Active non-dismissed findings ordered by severity descending.
    pub findings: Vec<WatchtowerFindingDto>,
    /// Findings suppressed by synced dismissals.
    pub dismissed_findings: Vec<WatchtowerFindingDto>,
    /// Non-fatal warnings (such as offline HIBP fallback).
    pub warnings: Vec<String>,
}

/// Unified secret generator input options.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub enum GeneratorInput {
    /// Random password (`8..=128` characters).
    #[serde(rename_all = "camelCase")]
    Password {
        /// Target character length.
        length: usize,
        /// Include `A..=Z`.
        uppercase: bool,
        /// Include `a..=z`.
        lowercase: bool,
        /// Include `0..=9`.
        digits: bool,
        /// Include punctuation symbols.
        symbols: bool,
        /// Exclude ambiguous characters (`0O1lI`).
        exclude_ambiguous: bool,
        /// Optional extra character set.
        #[serde(default)]
        custom_charset: Option<String>,
    },
    /// EFF Diceware passphrase (`3..=12` words).
    #[serde(rename_all = "camelCase")]
    Passphrase {
        /// Number of wordlist words.
        words: usize,
        /// Word separator (e.g. `"-"` or `" "`).
        separator: String,
        /// Word casing: `lower`, `title`, `upper`, or `randomWord`.
        case_style: String,
        /// Append a random digit to one word.
        include_number: bool,
        /// Append a random symbol to one word.
        include_symbol: bool,
    },
    /// Numeric PIN (`4..=16` digits).
    #[serde(rename_all = "camelCase")]
    Pin {
        /// Number of digits.
        length: usize,
        /// Reject identical (`0000`) and sequential (`1234`, `9876`) PINs.
        avoid_trivial: bool,
    },
    /// API token or RFC 4122 `UUIDv4`.
    #[serde(rename_all = "camelCase")]
    ApiToken {
        /// Output format: `hex`, `base64Url`, or `uuidV4`.
        format: String,
        /// Random byte length (`16..=64`; ignored for `uuidV4`).
        byte_len: usize,
        /// Optional non-secret prefix (e.g. `"dern_"`).
        #[serde(default)]
        prefix: Option<String>,
    },
    /// `OpenSSH` keypair (`private_key_pem` + `ssh-ed25519` public key, or
    /// explicit `ssh-mldsa44-ed25519` / `no-rsa` policy feedback).
    #[serde(rename_all = "camelCase")]
    SshKey {
        /// Optional key comment (e.g. `"alice@desktop"`).
        #[serde(default)]
        comment: String,
        /// Optional SSH algorithm (`"ssh-ed25519"`, `"ssh-mldsa44-ed25519"`, or `"ssh-rsa"`).
        #[serde(default)]
        algorithm: Option<String>,
    },
}

/// Live entropy and strength metrics for a generated or typed secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorStrengthDto {
    /// Ideal pool entropy in bits.
    pub theoretical_bits: f64,
    /// Observed Shannon entropy in bits.
    pub shannon_bits: f64,
    /// Pattern-adjusted effective entropy in bits.
    pub effective_bits: f64,
    /// Qualitative rating: `weak`, `fair`, `good`, or `strong`.
    pub level: String,
    /// Effective symbol or word pool size.
    pub pool_size: usize,
}

/// Newly generated secret output (zeroized on drop, redacted in `Debug`).
#[derive(Clone, PartialEq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct GeneratedSecretDto {
    /// Optional history entry identifier when recorded in encrypted Turso history.
    pub history_id: Option<String>,
    /// Secret kind (`password`, `passphrase`, `pin`, `apiToken`, `sshKey`).
    pub kind: String,
    /// Generated secret string (or `OpenSSH` private key PEM for `sshKey`).
    pub value: String,
    /// `ssh-ed25519` public key line for `sshKey`.
    pub public_value: Option<String>,
    /// `SHA256:...` fingerprint for `sshKey`.
    pub fingerprint: Option<String>,
    /// Strength breakdown.
    #[zeroize(skip)]
    pub strength: GeneratorStrengthDto,
}

impl std::fmt::Debug for GeneratedSecretDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeneratedSecretDto")
            .field("history_id", &self.history_id)
            .field("kind", &self.kind)
            .field("value", &"[REDACTED]")
            .field("public_value", &self.public_value)
            .field("fingerprint", &self.fingerprint)
            .field("strength", &self.strength)
            .finish()
    }
}

/// Non-secret summary of a locally stored encrypted generator history entry.
/// Raw values stay encrypted in Rust and require explicit reveal/copy by `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorHistorySummaryDto {
    /// Entry identifier.
    pub id: String,
    /// Secret kind (`password`, `passphrase`, `pin`, `apiToken`, `sshKey`).
    pub kind: String,
    /// Masked placeholder (never exposes raw secret).
    pub masked_preview: String,
    /// Character length of the underlying secret.
    pub value_len: usize,
    /// Optional associated domain or label.
    pub domain: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
}

/// Single revealed generator history entry returned on explicit user reveal.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct RevealedGeneratorEntryDto {
    /// Entry identifier.
    pub id: String,
    /// Secret kind.
    pub kind: String,
    /// Revealed secret value.
    pub value: String,
    /// Optional associated domain or label.
    pub domain: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
}

impl std::fmt::Debug for RevealedGeneratorEntryDto {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RevealedGeneratorEntryDto")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("value", &"[REDACTED]")
            .field("domain", &self.domain)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Supported import file formats for Import & Backup Studio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportFormatDto {
    /// 1Password `.1pux` ZIP export.
    OnePux,
    /// 1Password CSV export.
    OnePasswordCsv,
    /// Bitwarden or Vaultwarden JSON export.
    BitwardenJson,
    /// Bitwarden or Vaultwarden CSV export.
    BitwardenCsv,
    /// `KeePassXC` / `KeePass2` encrypted `.kdbx` v3 or v4 database.
    Kdbx,
    /// Apple Passwords CSV export.
    ApplePasswordsCsv,
    /// Google Chrome CSV password export.
    ChromeCsv,
    /// Microsoft Edge CSV password export.
    EdgeCsv,
    /// Mozilla Firefox CSV password export.
    FirefoxCsv,
    /// Auto-detected browser password CSV export.
    BrowserCsv,
    /// Developer `.env` file.
    DotEnv,
    /// Developer JSON secret map.
    JsonSecrets,
    /// FIDO Alliance Credential Exchange Format (`CXF`) passkey batch.
    FidoCxf,
    /// Dern encrypted `.dern-backup` archive.
    DernBackup,
}

/// Duplicate conflict resolution strategy during import commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportConflictPolicyDto {
    /// Keep the existing vault item untouched and skip the duplicate.
    Skip,
    /// Non-destructively merge non-conflicting URLs, tags, TOTP, custom sections, and passkeys.
    #[default]
    Merge,
    /// Rename imported duplicate (`"<name> (imported)"`) so both are preserved.
    Rename,
    /// Replace the existing item with the imported item.
    Overwrite,
}

/// Input payload for dry-run import parsing and preview.
#[derive(Clone, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewInput {
    /// Source import format.
    #[zeroize(skip)]
    pub format: ImportFormatDto,
    /// Base64-encoded file bytes, read through the `WebView` file picker.
    /// There is no path form, so the `WebView` cannot name other files.
    #[serde(default)]
    pub data_b64: Option<String>,
    /// Optional master password (for `.kdbx` or `.dern-backup`).
    #[serde(default)]
    pub password: Option<String>,
    /// Optional Base64-encoded `.kdbx` keyfile bytes.
    #[serde(default)]
    pub keyfile_b64: Option<String>,
    /// Target vault display name (used by `.env`, `jsonSecrets`, `fidoCxf`).
    #[serde(default)]
    pub vault_name: Option<String>,
    /// Target item display name (used by `.env`, `jsonSecrets`).
    #[serde(default)]
    pub item_name: Option<String>,
    /// When `true` for `.env`, splits `DATABASE_URL` and API keys into `#Database` / `#ApiKey`.
    #[serde(default)]
    pub smart_split: Option<bool>,
    /// Where each source vault goes. Empty until the user has chosen, when
    /// each goes to the vault of its name.
    #[serde(default)]
    #[zeroize(skip)]
    pub destinations: Vec<ImportDestinationInput>,
}

/// Where the user wants one vault of an import file to go.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportDestinationInput {
    /// The vault's name in the file.
    pub source_vault: String,
    /// Reference of the existing vault to use, or `None` for a new vault.
    #[serde(default)]
    pub existing_vault: Option<String>,
}

/// A vault found in an import file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSourceVaultDto {
    /// Its name in the file.
    pub name: String,
    /// Items in it.
    pub item_count: usize,
    /// Reference of the vault an earlier import of it went into. Choosing
    /// that one again updates the items.
    pub previous_vault: Option<String>,
}

/// An existing vault that an import can go into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportTargetVaultDto {
    /// Full `at:space/...` reference.
    pub vault: String,
    /// Display name.
    pub name: String,
}

impl std::fmt::Debug for ImportPreviewInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportPreviewInput")
            .field("format", &self.format)
            .field("has_data_b64", &self.data_b64.is_some())
            .field("has_password", &self.password.is_some())
            .field("has_keyfile", &self.keyfile_b64.is_some())
            .field("vault_name", &self.vault_name)
            .field("item_name", &self.item_name)
            .field("smart_split", &self.smart_split)
            .field("destinations", &self.destinations)
            .finish()
    }
}

/// Per-vault summary inside a dry-run import preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlannedVaultDto {
    /// Target vault name.
    pub name: String,
    /// Number of items queued into this vault.
    pub item_count: usize,
    /// Number of attachments queued for upload.
    pub attachment_count: usize,
    /// Number of passkeys queued for creation/attachment.
    pub passkey_count: usize,
    /// Item count grouped by CUE type.
    pub type_counts: BTreeMap<String, usize>,
    /// Required CUE core type names.
    pub required_core_types: Vec<String>,
}

/// Detected conflict between an imported item and an existing vault item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportConflictDto {
    /// Target vault name.
    pub vault_name: String,
    /// Zero-based item index within the planned vault.
    pub item_index: usize,
    /// Imported item name.
    pub imported_name: String,
    /// Imported CUE type.
    pub imported_kind: String,
    /// Existing matching item ID.
    pub existing_item_id: String,
    /// Existing matching item name.
    pub existing_name: String,
    /// Match reason (`sameName`, `sameCredentialId`, `sameUrlAndUsername`).
    pub reason: String,
    /// Recommended resolution strategy.
    pub suggested_policy: ImportConflictPolicyDto,
}

/// Non-fatal import parsing or commit warning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportWarningDto {
    /// Vault name, if applicable.
    pub vault_name: Option<String>,
    /// Item name, if applicable.
    pub item_name: Option<String>,
    /// Machine-readable warning code.
    pub code: String,
    /// Plain-language warning explanation.
    pub message: String,
}

/// Non-secret per-item preview entry (never exposes passwords or private keys).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItemPreviewDto {
    /// Target vault name.
    pub vault_name: String,
    /// Zero-based index inside target vault.
    pub item_index: usize,
    /// Display name.
    pub name: String,
    /// CUE item type (`#Login`, `#Database`, ...).
    pub kind: String,
    /// Tags.
    pub tags: Vec<String>,
    /// Whether item holds a TOTP seed.
    pub has_totp: bool,
    /// Number of passkeys on item.
    pub passkey_count: usize,
    /// Number of attachments on item.
    pub attachment_count: usize,
}

/// Dry-run preview summary returned before committing any imported items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreviewDto {
    /// Staged batch identifier for `commit_import` / `cancel_import`.
    pub preview_id: String,
    /// Human-readable source label.
    pub source: String,
    /// Whether the user should choose a destination for each source vault:
    /// the file is another password manager's export.
    pub asks_destination: bool,
    /// The vaults in the file, before any destination is applied.
    pub source_vaults: Vec<ImportSourceVaultDto>,
    /// Existing vaults the import can go into: this account's own, not
    /// shared with anyone.
    pub target_vaults: Vec<ImportTargetVaultDto>,
    /// Planned target vaults.
    pub planned_vaults: Vec<ImportPlannedVaultDto>,
    /// Total items across all planned vaults.
    pub total_items: usize,
    /// Total attachments across all planned vaults.
    pub total_attachments: usize,
    /// Total attachment bytes across all planned vaults.
    pub total_attachment_bytes: u64,
    /// Total passkeys across all planned vaults.
    pub total_passkeys: usize,
    /// Item counts grouped by CUE type.
    pub type_breakdown: BTreeMap<String, usize>,
    /// Detected duplicate/conflict items against existing vaults.
    pub conflicts: Vec<ImportConflictDto>,
    /// Non-fatal warnings.
    pub warnings: Vec<ImportWarningDto>,
    /// Non-secret item previews.
    pub items: Vec<ImportItemPreviewDto>,
    /// Security guidance (e.g. plaintext cleanup reminder).
    pub security_reminder: String,
}

/// Per-item conflict resolution override submitted to `commit_import`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOverrideInput {
    /// Vault name.
    pub vault_name: String,
    /// Item name.
    pub item_name: String,
    /// Override conflict strategy.
    pub policy: ImportConflictPolicyDto,
}

/// Commit summary returned after applying a staged import or backup restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportApplyReportDto {
    /// Newly created vault display names.
    pub created_vaults: Vec<String>,
    /// Number of items written (created, merged, overwritten, or renamed).
    pub written_items: usize,
    /// Number of duplicate items skipped.
    pub skipped_items: usize,
    /// Number of existing items merged non-destructively.
    pub merged_items: usize,
    /// Number of attachments encrypted and uploaded.
    pub uploaded_attachments: usize,
    /// Number of passkeys imported.
    pub imported_passkeys: usize,
    /// Non-fatal warnings emitted during commit.
    pub warnings: Vec<ImportWarningDto>,
}

/// Unencrypted authenticated metadata header of a `.dern-backup` archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupHeaderDto {
    /// Magic format string (`"dern-backup"`).
    pub format: String,
    /// Format version (`1`).
    pub version: u16,
    /// Archive creation timestamp in Unix seconds.
    pub created_at: u64,
    /// Optional owning account DID.
    pub account_did: Option<String>,
    /// KDF identifier (`"argon2id-v19"`).
    pub kdf: String,
    /// Argon2id memory cost in KiB.
    pub m_cost: u32,
    /// Argon2id iteration count.
    pub t_cost: u32,
    /// Argon2id lane count.
    pub p_cost: u32,
    /// AEAD cipher identifier (`"xchacha20-poly1305"`).
    pub cipher: String,
}

/// Summary returned after exporting an encrypted `.dern-backup` archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupExportSummaryDto {
    /// Account DID exported.
    pub did: String,
    /// Export timestamp in Unix seconds.
    pub created_at: u64,
    /// Path of the new `0600` archive in Dern's private backups directory.
    pub saved_path: String,
    /// Encrypted archive byte length.
    pub size_bytes: usize,
    /// Number of vaults included.
    pub vault_count: usize,
    /// Number of items included.
    pub item_count: usize,
    /// Number of encrypted attachments included.
    pub attachment_count: usize,
    /// Problems found while reading the vaults: the archive may lack items.
    pub warnings: Vec<ImportWarningDto>,
}

/// Interactive `ATProto` OAuth loopback sign-in session state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignInSessionDto {
    /// Unique sign-in session ID.
    pub session_id: String,
    /// Handle or DID entered by the user.
    pub handle: String,
    /// Resolved account DID (`did:plc:...` or `did:web:...`).
    pub did: Option<String>,
    /// Resolved PDS endpoint URL.
    pub pds: Option<String>,
    /// OAuth authorization URL for browser approval (cleared once authenticated).
    pub auth_url: Option<String>,
    /// Session state (`awaitingCallback`, `authenticated`, `failed`, `cancelled`).
    pub state: String,
    /// Whether Dern records already exist for this DID on the PDS.
    pub account_exists: Option<bool>,
    /// Verified root key fingerprint if an existing Dern account was found.
    pub root_fingerprint: Option<String>,
    /// Number of active devices found on an existing Dern account.
    pub active_device_count: Option<usize>,
    /// Error message if sign-in failed.
    pub error: Option<String>,
}

/// Local device settings. Account secrets never cross the webview boundary.
#[derive(Clone, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OnboardingInitInput {
    /// Completed OAuth session.
    pub sign_in_session_id: String,
    /// Local label.
    pub device_name: String,
    /// Passphrase for the local keyring only.
    pub keyring_passphrase: String,
}

/// Public setup result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingInitResultDto {
    /// Updated unlocked desktop status.
    pub status: DesktopStatusDto,
    /// Public trust anchor (`did#fingerprint`) for out-of-band verification.
    pub trust_anchor: String,
}

/// Input payload for recovering an existing Dern account onto this desktop.
pub type OnboardingRecoverInput = OnboardingInitInput;

/// Result returned after recovering an existing Dern account onto this desktop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingRecoverResultDto {
    /// Updated unlocked desktop status.
    pub status: DesktopStatusDto,
    /// Non-fatal errors for any vaults that could not be opened during recovery.
    pub failed_vaults: Vec<String>,
}

/// Input payload for enrolling this desktop via QR device pairing after OAuth sign-in.
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OnboardingPairInput {
    /// Completed `SignInSessionDto` session ID.
    pub sign_in_session_id: String,
    /// Human-readable device label.
    pub device_name: String,
    /// Local keyring passphrase protecting this device's keyring.
    pub keyring_passphrase: String,
    /// Optional `dernpair:` ticket scanned/pasted from an enrolled device.
    pub ticket: Option<String>,
}

impl Zeroize for OnboardingPairInput {
    fn zeroize(&mut self) {
        self.sign_in_session_id.zeroize();
        self.device_name.zeroize();
        self.keyring_passphrase.zeroize();
        self.ticket.zeroize();
    }
}

impl Drop for OnboardingPairInput {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for OnboardingPairInput {}

impl std::fmt::Debug for OnboardingPairInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OnboardingPairInput")
            .field("sign_in_session_id", &self.sign_in_session_id)
            .field("device_name", &self.device_name)
            .field("keyring_passphrase", &"[REDACTED]")
            .field("ticket", &self.ticket.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}
