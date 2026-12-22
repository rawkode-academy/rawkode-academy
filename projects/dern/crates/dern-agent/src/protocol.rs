//! Typed request/response protocol for `dern-agent` IPC and E2E Native
//! Messaging channels.
//!
//! Secret-bearing request and response structures implement [`Zeroize`] and
//! [`ZeroizeOnDrop`], and redact secret fields in [`std::fmt::Debug`].

use std::collections::BTreeMap;

use dern_core::item::{CustomSection, UrlBinding};
use dern_core::ports::IndexedItemMeta;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{AgentError, AgentErrorCode};
use crate::ipc::PeerIdentity;
use crate::ssh::SshIdentity;

/// Longest forwarded executable path or process name the agent accepts, in
/// bytes. Short enough that an approval prompt shows it whole, so padding
/// cannot push the verified relay out of view.
const MAX_FORWARDED_FIELD_BYTES: usize = 256;

/// Whether `text` is safe to show in an approval prompt: not empty, at most
/// [`MAX_FORWARDED_FIELD_BYTES`] long, no control, format or bidirectional
/// characters, no whitespace but single inner spaces.
fn is_displayable_forwarded_field(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_FORWARDED_FIELD_BYTES
        && !text.starts_with(' ')
        && !text.ends_with(' ')
        && !text.contains("  ")
        && !text
            .chars()
            .any(|c| c.is_control() || (c.is_whitespace() && c != ' ') || is_format_character(c))
}

/// Unicode general category `Cf` (format characters), which includes the
/// bidirectional overrides and isolates that reorder how text is shown, and
/// the zero-width characters that hide text.
fn is_format_character(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// Process that asked a relay, such as the standalone SSH agent proxy, to
/// make a request.
///
/// The relay reports it and the agent cannot verify it. The agent honours it
/// only from a trusted relay, checks it against its peer policy and shows it
/// as unverified, after the verified relay.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ForwardedPeer {
    /// Process ID of the requester, if known.
    #[serde(default)]
    pub pid: Option<u32>,
    /// Executable path of the requester, if known.
    #[serde(default)]
    pub executable: Option<String>,
    /// Command name of the requester, if known.
    #[serde(default)]
    pub process_name: Option<String>,
}

impl ForwardedPeer {
    /// Describes `peer` for forwarding to the agent, leaving out any field
    /// the agent would refuse to show (too long, or with control, format or
    /// bidirectional characters).
    #[must_use]
    pub fn from_peer(peer: &PeerIdentity) -> Self {
        Self {
            pid: peer.pid,
            executable: peer
                .executable
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned())
                .filter(|text| is_displayable_forwarded_field(text)),
            process_name: peer
                .process_name
                .clone()
                .filter(|text| is_displayable_forwarded_field(text)),
        }
    }

    /// Converts a forwarded requester into a [`PeerIdentity`], refusing
    /// oversized fields and characters that could hide or reorder text in an
    /// approval prompt.
    pub(crate) fn to_peer_identity(&self) -> crate::error::Result<PeerIdentity> {
        fn checked(value: Option<&String>) -> crate::error::Result<Option<String>> {
            match value {
                Some(text) if !is_displayable_forwarded_field(text) => {
                    Err(AgentError::InvalidRequest(
                        "forwarded requester field is too long or has characters that cannot \
                         be shown safely"
                            .into(),
                    ))
                }
                other => Ok(other.cloned()),
            }
        }
        Ok(PeerIdentity {
            uid: None,
            gid: None,
            pid: self.pid,
            executable: checked(self.executable.as_ref())?.map(std::path::PathBuf::from),
            process_name: checked(self.process_name.as_ref())?,
        })
    }
}

/// Reason the agent daemon locked or cleared unlocked memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockReason {
    /// Explicit lock request from a client.
    Manual,
    /// Idle time-to-live expired.
    IdleTimeout,
    /// Wall-clock jumped ahead of monotonic clock across suspend/sleep.
    SleepJump,
    /// OS sleep / suspend notification (`logind`, `NSWorkspace`, `WTS`).
    OsSleep,
    /// OS screen lock / session lock notification.
    OsScreenLock,
    /// Daemon shutting down.
    Shutdown,
}

impl Zeroize for LockReason {
    fn zeroize(&mut self) {
        *self = Self::Manual;
    }
}

/// Every agent lock reason has a session counterpart.
impl From<LockReason> for dern_session::LockReason {
    fn from(reason: LockReason) -> Self {
        match reason {
            LockReason::Manual => Self::Explicit,
            LockReason::IdleTimeout => Self::Idle,
            LockReason::SleepJump => Self::SleepJump,
            LockReason::OsSleep => Self::Sleep,
            LockReason::OsScreenLock => Self::OsLocked,
            LockReason::Shutdown => Self::Quit,
        }
    }
}

/// A session lock reason in the agent's wire form. The wire enum does not
/// change, so `Background`, `AccountReset` and `Purge`, which the agent
/// never reports, have no counterpart and are returned unchanged as the
/// error.
impl TryFrom<dern_session::LockReason> for LockReason {
    type Error = dern_session::LockReason;

    fn try_from(reason: dern_session::LockReason) -> std::result::Result<Self, Self::Error> {
        use dern_session::LockReason as Session;
        match reason {
            Session::Explicit => Ok(Self::Manual),
            Session::Idle => Ok(Self::IdleTimeout),
            Session::SleepJump => Ok(Self::SleepJump),
            Session::Sleep => Ok(Self::OsSleep),
            Session::OsLocked => Ok(Self::OsScreenLock),
            Session::Quit => Ok(Self::Shutdown),
            Session::Background | Session::AccountReset | Session::Purge => Err(reason),
        }
    }
}

/// Summary of the daemon's current lock and session state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatus {
    /// Whether a keyring and vault engine are currently unlocked in memory.
    pub unlocked: bool,
    /// Currently active account DID, if unlocked.
    pub active_did: Option<String>,
    /// Display label of the currently active profile, if unlocked.
    pub active_label: Option<String>,
    /// Number of account profiles in the unlocked keyring.
    pub profile_count: usize,
    /// Configured idle auto-lock timeout in seconds.
    pub idle_ttl_secs: u64,
    /// Approximate remaining seconds before idle auto-lock, if unlocked.
    pub idle_remaining_secs: Option<u64>,
    /// Most recent lock reason, if locked after a session.
    pub last_lock_reason: Option<LockReason>,
    /// Number of paired Native Messaging sessions currently active.
    pub paired_nmh_sessions: usize,
    /// Bound IPC socket path or named pipe address.
    pub socket_path: String,
    /// Bound OpenSSH `SSH_AUTH_SOCK` socket path, if active on this daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_socket_path: Option<String>,
    /// Daemon crate version string.
    pub version: String,
}

/// Non-secret summary of a stored account profile in the multi-account keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInfo {
    /// Account DID (`did:plc:...` or `did:web:...`).
    pub did: String,
    /// Human-readable profile label.
    pub label: String,
    /// Whether this profile is currently active.
    pub active: bool,
    /// Device lifecycle state (`fresh`, `pairing`, `active`, `revoked`).
    pub state: String,
    /// This device's identifier for the profile, if enrolled.
    pub device_id: Option<String>,
    /// Whether a PDS session configuration is present.
    pub has_session: bool,
}

/// Summary of an accessible Dern vault.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSummary {
    /// Canonical `at:space/...` reference.
    pub vault: String,
    /// Decrypted vault name.
    pub name: String,
    /// Current verified epoch.
    pub epoch: u64,
    /// This account's role in the vault (`owner`, `writer`, `reader`), if any.
    pub role: Option<String>,
    /// Number of active items in the vault.
    pub item_count: usize,
}

/// Non-secret search hit from the encrypted local item index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
// Mirrors `IndexedItemMeta`'s four independent item flags in wire JSON.
#[allow(clippy::struct_excessive_bools)]
pub struct ItemSearchResult {
    /// Vault holding this item (`at:space/...`).
    pub vault: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name.
    pub name: String,
    /// Item type (for example `#Login`, `#Passkey`).
    pub kind: String,
    /// User tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Associated URLs / app URIs.
    #[serde(default)]
    pub urls: Vec<String>,
    /// Favourite flag.
    #[serde(default)]
    pub favorite: bool,
    /// Archived flag.
    #[serde(default)]
    pub archived: bool,
    /// Trashed flag.
    #[serde(default)]
    pub trashed: bool,
    /// Whether the item holds a TOTP secret.
    #[serde(default)]
    pub has_totp: bool,
    /// Last update timestamp in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
}

impl From<&IndexedItemMeta> for ItemSearchResult {
    fn from(meta: &IndexedItemMeta) -> Self {
        Self {
            vault: meta.vault.as_str().to_owned(),
            item_id: meta.item_id.clone(),
            name: meta.name.clone(),
            kind: meta.kind.as_str().to_owned(),
            tags: meta.tags.clone(),
            urls: meta.urls.clone(),
            favorite: meta.favorite,
            archived: meta.archived,
            trashed: meta.trashed,
            has_totp: meta.has_totp,
            updated_at: meta.updated_at,
        }
    }
}

/// Recursively overwrites string contents inside a JSON value before dropping.
pub(crate) fn zeroize_json_value(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::String(s) => s.zeroize(),
        serde_json::Value::Array(arr) => {
            while let Some(mut elem) = arr.pop() {
                zeroize_json_value(&mut elem);
            }
        }
        serde_json::Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for mut k in keys {
                if let Some(mut val) = map.remove(&k) {
                    zeroize_json_value(&mut val);
                }
                k.zeroize();
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
    *v = serde_json::Value::Null;
}

/// Decrypted item details returned by `GetItem`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetail {
    /// Target vault reference (`at:space/...`).
    pub vault: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Display name.
    pub name: String,
    /// CUE item type (such as `#Login`).
    pub kind: String,
    /// Item version number.
    pub version: u64,
    /// Stored fields.
    pub fields: BTreeMap<String, String>,
    /// Evaluated fields (including CUE-derived fields).
    pub evaluated: serde_json::Value,
    /// Free-text notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// User tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Favourite flag.
    #[serde(default)]
    pub favorite: bool,
    /// Archived flag.
    #[serde(default)]
    pub archived: bool,
    /// Whether this item is flagged for secret rotation.
    #[serde(default)]
    pub needs_rotation: bool,
    /// Associated URL bindings.
    #[serde(default)]
    pub urls: Vec<UrlBinding>,
    /// Custom sections.
    #[serde(default)]
    pub sections: Vec<CustomSection>,
}

impl std::fmt::Debug for ItemDetail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemDetail")
            .field("vault", &self.vault)
            .field("item_id", &self.item_id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("version", &self.version)
            .field("field_count", &self.fields.len())
            .field("needs_rotation", &self.needs_rotation)
            .finish_non_exhaustive()
    }
}

impl Zeroize for ItemDetail {
    fn zeroize(&mut self) {
        self.vault.zeroize();
        self.item_id.zeroize();
        self.name.zeroize();
        self.kind.zeroize();
        self.version.zeroize();
        while let Some((mut k, mut v)) = self.fields.pop_first() {
            k.zeroize();
            v.zeroize();
        }
        zeroize_json_value(&mut self.evaluated);
        self.notes.zeroize();
        while let Some(mut tag) = self.tags.pop() {
            tag.zeroize();
        }
        self.favorite.zeroize();
        self.archived.zeroize();
        self.needs_rotation.zeroize();
        while let Some(mut u) = self.urls.pop() {
            u.zeroize();
        }
        while let Some(mut s) = self.sections.pop() {
            s.zeroize();
        }
    }
}

impl Drop for ItemDetail {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for ItemDetail {}

/// The item, and the version of it, that a `PutItem` replaces.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Zeroize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRevision {
    /// Stable item identifier.
    pub item_id: String,
    /// Version the new content was made from.
    pub version: u64,
}

/// Item write payload for `PutItem`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PutItemPayload {
    /// The item to update. Without it the item is new, and a name already in
    /// use is refused.
    #[serde(default)]
    pub replaces: Option<ItemRevision>,
    /// Item display name.
    pub name: String,
    /// Item type (e.g. `#Login`).
    pub kind: String,
    /// Schema fields.
    pub fields: BTreeMap<String, String>,
    /// Free-text notes.
    #[serde(default)]
    pub notes: Option<String>,
    /// User tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Favourite flag.
    #[serde(default)]
    pub favorite: bool,
    /// Archived flag.
    #[serde(default)]
    pub archived: bool,
    /// Website URLs and app URIs.
    #[serde(default)]
    pub urls: Vec<UrlBinding>,
    /// Custom sections.
    #[serde(default)]
    pub sections: Vec<CustomSection>,
}

impl std::fmt::Debug for PutItemPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PutItemPayload")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("field_count", &self.fields.len())
            .finish_non_exhaustive()
    }
}

impl Zeroize for PutItemPayload {
    fn zeroize(&mut self) {
        self.replaces.zeroize();
        self.name.zeroize();
        self.kind.zeroize();
        while let Some((mut k, mut v)) = self.fields.pop_first() {
            k.zeroize();
            v.zeroize();
        }
        self.notes.zeroize();
        while let Some(mut t) = self.tags.pop() {
            t.zeroize();
        }
        self.favorite.zeroize();
        self.archived.zeroize();
        while let Some(mut u) = self.urls.pop() {
            u.zeroize();
        }
        while let Some(mut s) = self.sections.pop() {
            s.zeroize();
        }
    }
}

impl Drop for PutItemPayload {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PutItemPayload {}

/// Live RFC 6238 TOTP code generated by the agent.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpResult {
    /// Generated decimal OTP digits.
    pub code: String,
    /// Period length in seconds.
    pub period: u64,
    /// Remaining seconds for this code.
    pub remaining: u64,
}

impl std::fmt::Debug for TotpResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TotpResult")
            .field("code", &"[REDACTED]")
            .field("period", &self.period)
            .field("remaining", &self.remaining)
            .finish()
    }
}

impl Zeroize for TotpResult {
    fn zeroize(&mut self) {
        self.code.zeroize();
        self.period.zeroize();
        self.remaining.zeroize();
    }
}

impl Drop for TotpResult {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for TotpResult {}

/// Evaluated environment variables returned by `EnvForVault`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvResult {
    /// Vault reference.
    pub vault: String,
    /// Validated `NAME -> VALUE` map.
    pub vars: BTreeMap<String, String>,
}

impl std::fmt::Debug for EnvResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnvResult")
            .field("vault", &self.vault)
            .field("var_count", &self.vars.len())
            .finish_non_exhaustive()
    }
}

impl Zeroize for EnvResult {
    fn zeroize(&mut self) {
        self.vault.zeroize();
        while let Some((mut k, mut v)) = self.vars.pop_first() {
            k.zeroize();
            v.zeroize();
        }
    }
}

impl Drop for EnvResult {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for EnvResult {}

/// Passkey creation parameters sent to `CreatePasskey`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCreatePayload {
    /// Relying Party ID (domain, e.g. `github.com`).
    pub rp_id: String,
    /// Optional Relying Party display name.
    #[serde(default)]
    pub rp_name: Option<String>,
    /// User account name / handle display string.
    pub user_name: String,
    /// Optional user display name.
    #[serde(default)]
    pub user_display_name: Option<String>,
    /// Base64url-encoded `WebAuthn` `user.id`.
    pub user_handle_b64: String,
    /// Base64url-encoded `WebAuthn` challenge.
    pub challenge_b64: String,
    /// Caller origin (`https://...` or `android:apk-key-hash:...`).
    pub origin: String,
    /// COSE algorithm identifier (defaults to `-7` ES256).
    #[serde(default)]
    pub alg: Option<i64>,
    /// Base64url credential IDs already registered for this account.
    #[serde(default)]
    pub exclude_credentials: Vec<String>,
    /// Optional existing `#Login` item name to attach the passkey onto.
    #[serde(default)]
    pub target_login_name: Option<String>,
}

impl std::fmt::Debug for PasskeyCreatePayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyCreatePayload")
            .field("rp_id", &self.rp_id)
            .field("origin", &self.origin)
            .field("user_name", &self.user_name)
            .field("target_login_name", &self.target_login_name)
            .finish_non_exhaustive()
    }
}

impl Zeroize for PasskeyCreatePayload {
    fn zeroize(&mut self) {
        self.rp_id.zeroize();
        self.rp_name.zeroize();
        self.user_name.zeroize();
        self.user_display_name.zeroize();
        self.user_handle_b64.zeroize();
        self.challenge_b64.zeroize();
        self.origin.zeroize();
        self.alg.zeroize();
        while let Some(mut c) = self.exclude_credentials.pop() {
            c.zeroize();
        }
        self.target_login_name.zeroize();
    }
}

impl Drop for PasskeyCreatePayload {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyCreatePayload {}

/// Passkey registration output returned by `CreatePasskey`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyCreatedResult {
    /// Vault where the passkey item was stored.
    pub vault: String,
    /// Stored item identifier.
    pub item_id: String,
    /// Base64url-encoded credential ID.
    pub credential_id_b64: String,
    /// Relying Party ID.
    pub rp_id: String,
    /// Base64url-encoded CBOR attestationObject.
    pub attestation_object_b64: String,
    /// Base64url-encoded `clientDataJSON`.
    pub client_data_json_b64: String,
    /// Base64url-encoded authenticatorData.
    pub authenticator_data_b64: String,
    /// Base64url-encoded `SubjectPublicKeyInfo` (DER) public key.
    pub public_key_spki_b64: String,
    /// COSE algorithm identifier (`-7` ES256).
    pub alg: i64,
}

impl std::fmt::Debug for PasskeyCreatedResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyCreatedResult")
            .field("vault", &self.vault)
            .field("item_id", &self.item_id)
            .field("rp_id", &self.rp_id)
            .field("alg", &self.alg)
            .finish_non_exhaustive()
    }
}

impl Zeroize for PasskeyCreatedResult {
    fn zeroize(&mut self) {
        self.vault.zeroize();
        self.item_id.zeroize();
        self.credential_id_b64.zeroize();
        self.rp_id.zeroize();
        self.attestation_object_b64.zeroize();
        self.client_data_json_b64.zeroize();
        self.authenticator_data_b64.zeroize();
        self.public_key_spki_b64.zeroize();
        self.alg.zeroize();
    }
}

impl Drop for PasskeyCreatedResult {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyCreatedResult {}

/// Passkey assertion parameters sent to `GetPasskeyAssertion`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAssertionPayload {
    /// Relying Party ID.
    pub rp_id: String,
    /// Caller origin.
    pub origin: String,
    /// Base64url-encoded `WebAuthn` challenge.
    pub challenge_b64: String,
    /// Allowed credential IDs (base64url). Empty allows discoverable credentials.
    #[serde(default)]
    pub allow_credentials: Vec<String>,
    /// Optional specific item identifier or name to assert with.
    #[serde(default)]
    pub item_id: Option<String>,
}

impl std::fmt::Debug for PasskeyAssertionPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyAssertionPayload")
            .field("rp_id", &self.rp_id)
            .field("origin", &self.origin)
            .field("allow_count", &self.allow_credentials.len())
            .finish_non_exhaustive()
    }
}

impl Zeroize for PasskeyAssertionPayload {
    fn zeroize(&mut self) {
        self.rp_id.zeroize();
        self.origin.zeroize();
        self.challenge_b64.zeroize();
        while let Some(mut c) = self.allow_credentials.pop() {
            c.zeroize();
        }
        self.item_id.zeroize();
    }
}

impl Drop for PasskeyAssertionPayload {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyAssertionPayload {}

/// Passkey assertion response returned by `GetPasskeyAssertion`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasskeyAssertionResult {
    /// Vault holding the passkey item.
    pub vault: String,
    /// Item identifier holding the passkey.
    pub item_id: String,
    /// Base64url-encoded credential ID.
    pub credential_id_b64: String,
    /// Base64url-encoded `WebAuthn` `userHandle`.
    pub user_handle_b64: String,
    /// Base64url-encoded `WebAuthn` `authenticatorData`.
    pub authenticator_data_b64: String,
    /// Base64url-encoded `WebAuthn` `clientDataJSON`.
    pub client_data_json_b64: String,
    /// Base64url-encoded `WebAuthn` DER signature.
    pub signature_b64: String,
    /// Updated signature counter.
    pub sign_count: u32,
}

impl std::fmt::Debug for PasskeyAssertionResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PasskeyAssertionResult")
            .field("vault", &self.vault)
            .field("item_id", &self.item_id)
            .field("sign_count", &self.sign_count)
            .finish_non_exhaustive()
    }
}

impl Zeroize for PasskeyAssertionResult {
    fn zeroize(&mut self) {
        self.vault.zeroize();
        self.item_id.zeroize();
        self.credential_id_b64.zeroize();
        self.user_handle_b64.zeroize();
        self.authenticator_data_b64.zeroize();
        self.client_data_json_b64.zeroize();
        self.signature_b64.zeroize();
        self.sign_count.zeroize();
    }
}

impl Drop for PasskeyAssertionResult {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyAssertionResult {}

/// Unlock credential supplied to [`AgentRequest::Unlock`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UnlockMethod {
    /// Unlock with the keyring passphrase (runs Argon2id inside the daemon).
    Passphrase {
        /// Keyring passphrase, wiped on drop.
        passphrase: String,
    },
    /// Unlock with an external 32-byte key (base64url/base64-encoded).
    DeviceKey {
        /// Base64-encoded 32-byte key, wiped on drop.
        key_b64: String,
    },
    /// Unlock using the server's configured OS/hardware `KeyProtector`.
    SystemProtector,
}

impl std::fmt::Debug for UnlockMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Passphrase { .. } => f.write_str("UnlockMethod::Passphrase([REDACTED])"),
            Self::DeviceKey { .. } => f.write_str("UnlockMethod::DeviceKey([REDACTED])"),
            Self::SystemProtector => f.write_str("UnlockMethod::SystemProtector"),
        }
    }
}

impl Zeroize for UnlockMethod {
    fn zeroize(&mut self) {
        match self {
            Self::Passphrase { passphrase } => passphrase.zeroize(),
            Self::DeviceKey { key_b64 } => key_b64.zeroize(),
            Self::SystemProtector => {}
        }
    }
}

impl Drop for UnlockMethod {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for UnlockMethod {}

/// Action requested for `PairingCode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum PairingCodeAction {
    /// List pending and active Native Messaging pairing sessions.
    ListPending,
    /// Fetch the 6-digit SAS pairing code for `session_id`.
    Get {
        /// Session identifier.
        session_id: String,
    },
    /// Confirm the 6-digit SAS pairing code for `session_id`.
    Confirm {
        /// Session identifier.
        session_id: String,
        /// 6-digit pairing SAS code entered/confirmed by the user.
        code: String,
    },
}

impl Zeroize for PairingCodeAction {
    fn zeroize(&mut self) {
        match self {
            Self::ListPending => {}
            Self::Get { session_id } => session_id.zeroize(),
            Self::Confirm { session_id, code } => {
                session_id.zeroize();
                code.zeroize();
            }
        }
    }
}

/// Summary of a pending or confirmed Native Messaging pairing session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPairing {
    /// Session identifier.
    pub session_id: String,
    /// Validated browser extension origin.
    pub origin: String,
    /// 6-digit Short Authentication String (SAS) code.
    pub sas_code: String,
    /// Unix creation timestamp in seconds.
    pub created_at: u64,
    /// Whether the user has confirmed this pairing.
    pub confirmed: bool,
}

impl Zeroize for PendingPairing {
    fn zeroize(&mut self) {
        self.session_id.zeroize();
        self.origin.zeroize();
        self.sas_code.zeroize();
        self.created_at.zeroize();
        self.confirmed.zeroize();
    }
}

/// Kind of sensitive operation gated by [`AgentRequest::ApproveAction`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionKind {
    /// Unlocking the daemon.
    Unlock,
    /// Reading a secret item or TOTP code.
    ReadSecret,
    /// Writing or updating an item.
    WriteItem,
    /// Creating a `WebAuthn` passkey.
    CreatePasskey,
    /// Signing a `WebAuthn` passkey assertion.
    AssertPasskey,
    /// Confirming a browser Native Messaging pairing SAS code.
    NmhPairing,
    /// Signing an SSH challenge (Phase 7).
    SshSign,
}

impl Zeroize for ActionKind {
    fn zeroize(&mut self) {
        *self = Self::Unlock;
    }
}

/// Outcome of an interactive approval request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionApproval {
    /// Action category.
    pub action: ActionKind,
    /// Human-readable description of the operation.
    pub summary: String,
    /// Caller origin (for browser extension operations).
    pub origin: Option<String>,
    /// Target vault reference, if any.
    pub vault: Option<String>,
    /// Target item name or ID, if any.
    pub item: Option<String>,
    /// Whether the action was approved.
    pub approved: bool,
}

impl Zeroize for ActionApproval {
    fn zeroize(&mut self) {
        self.action.zeroize();
        self.summary.zeroize();
        self.origin.zeroize();
        self.vault.zeroize();
        self.item.zeroize();
        self.approved.zeroize();
    }
}

/// Payload for `SshSign`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSignPayload {
    /// Target SSH key item name, item ID, `SHA256:...` fingerprint, or public key.
    pub key_id: String,
    /// Base64-encoded challenge/payload to sign.
    pub data_b64: String,
    /// Optional `SSHSIG` namespace (for example `"git"`). When present, returns
    /// standard `-----BEGIN SSH SIGNATURE-----` armor; otherwise returns a
    /// base64-encoded `OpenSSH` wire signature blob.
    #[serde(default)]
    pub namespace: Option<String>,
}

impl std::fmt::Debug for SshSignPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SshSignPayload")
            .field("key_id", &self.key_id)
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

impl Zeroize for SshSignPayload {
    fn zeroize(&mut self) {
        self.key_id.zeroize();
        self.data_b64.zeroize();
        self.namespace.zeroize();
    }
}

impl Drop for SshSignPayload {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SshSignPayload {}

/// Response payload for `SshSign`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshSignResult {
    /// Armored `SSHSIG` signature (`-----BEGIN SSH SIGNATURE-----...`) when
    /// `namespace` was supplied, or base64-encoded SSH wire signature blob.
    pub signature: String,
}

impl std::fmt::Debug for SshSignResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SshSignResult([REDACTED])")
    }
}

impl Zeroize for SshSignResult {
    fn zeroize(&mut self) {
        self.signature.zeroize();
    }
}

impl Drop for SshSignResult {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for SshSignResult {}

/// E2E-encrypted Native Messaging wire envelope relayed between `dern-nmh` and
/// `dern-agent`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NmhWireMessage {
    /// Browser extension handshake hello carrying an ephemeral X-Wing public key
    /// and a commitment to the client nonce, which is revealed only after the
    /// agent has sent its own values in [`Self::ServerHello`].
    Hello {
        /// Protocol version (`2`).
        version: u16,
        /// Caller origin (`chrome-extension://...` or `moz-extension://...`).
        origin: String,
        /// Base64-encoded SHA-256 commitment to the 32-byte client nonce.
        /// Defaults to empty so a version 1 `Hello`, which has no commitment,
        /// still parses and is refused with a clear version error.
        #[serde(default)]
        client_nonce_commitment_b64: String,
        /// Base64-encoded X-Wing encapsulation key (1216 bytes).
        client_kem_pub_b64: String,
    },
    /// Agent handshake reply sealing the shared session secret to the browser's
    /// ephemeral X-Wing key.
    ServerHello {
        /// Protocol version (`2`).
        version: u16,
        /// Unique session identifier.
        session_id: String,
        /// Base64-encoded 32-byte server nonce.
        server_nonce_b64: String,
        /// Base64-encoded X-Wing KEM ciphertext (`enc`, 1120 bytes).
        kem_enc_b64: String,
        /// Base64-encoded ChaCha20-Poly1305 ciphertext (`ct`) carrying `(session_secret, server_nonce)`.
        kem_ct_b64: String,
        /// Whether user confirmation of the 6-digit SAS code is required.
        pairing_required: bool,
    },
    /// Browser extension reveal of the client nonce committed to in
    /// [`Self::Hello`]. Both sides derive the channel keys and the SAS code only
    /// once it is revealed.
    RevealNonce {
        /// Session identifier.
        session_id: String,
        /// Base64-encoded 32-byte client nonce.
        client_nonce_b64: String,
    },
    /// Agent acknowledgement that the revealed client nonce matched its
    /// commitment and the session is established.
    NonceAccepted {
        /// Session identifier.
        session_id: String,
    },
    /// User-confirmed 6-digit SAS pairing check sent inside or alongside handshake.
    ConfirmPairing {
        /// Session identifier.
        session_id: String,
        /// 6-digit SAS code.
        sas_code: String,
    },
    /// E2E-encrypted frame under the X-Wing-derived `XChaCha20-Poly1305` channel key.
    Encrypted {
        /// Session identifier.
        session_id: String,
        /// Monotonic per-direction frame sequence number.
        seq: u64,
        /// Base64-encoded 24-byte nonce.
        nonce_b64: String,
        /// Base64-encoded AEAD ciphertext.
        ct_b64: String,
    },
    /// Unencrypted protocol error (returned only before session establishment or
    /// on framing/pairing errors).
    Error {
        /// Wire error code.
        code: AgentErrorCode,
        /// Human-readable error message.
        message: String,
    },
}

impl std::fmt::Debug for NmhWireMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Hello {
                version, origin, ..
            } => f
                .debug_struct("NmhWireMessage::Hello")
                .field("version", version)
                .field("origin", origin)
                .finish_non_exhaustive(),
            Self::ServerHello {
                version,
                session_id,
                pairing_required,
                ..
            } => f
                .debug_struct("NmhWireMessage::ServerHello")
                .field("version", version)
                .field("session_id", session_id)
                .field("pairing_required", pairing_required)
                .finish_non_exhaustive(),
            Self::RevealNonce { session_id, .. } => f
                .debug_struct("NmhWireMessage::RevealNonce")
                .field("session_id", session_id)
                .finish_non_exhaustive(),
            Self::NonceAccepted { session_id } => f
                .debug_struct("NmhWireMessage::NonceAccepted")
                .field("session_id", session_id)
                .finish(),
            Self::ConfirmPairing { session_id, .. } => f
                .debug_struct("NmhWireMessage::ConfirmPairing")
                .field("session_id", session_id)
                .field("sas_code", &"[REDACTED]")
                .finish(),
            Self::Encrypted {
                session_id, seq, ..
            } => f
                .debug_struct("NmhWireMessage::Encrypted")
                .field("session_id", session_id)
                .field("seq", seq)
                .finish_non_exhaustive(),
            Self::Error { code, message } => f
                .debug_struct("NmhWireMessage::Error")
                .field("code", code)
                .field("message", message)
                .finish(),
        }
    }
}

impl Zeroize for NmhWireMessage {
    fn zeroize(&mut self) {
        match self {
            Self::Hello {
                version,
                origin,
                client_nonce_commitment_b64,
                client_kem_pub_b64,
            } => {
                version.zeroize();
                origin.zeroize();
                client_nonce_commitment_b64.zeroize();
                client_kem_pub_b64.zeroize();
            }
            Self::RevealNonce {
                session_id,
                client_nonce_b64,
            } => {
                session_id.zeroize();
                client_nonce_b64.zeroize();
            }
            Self::NonceAccepted { session_id } => {
                session_id.zeroize();
            }
            Self::ServerHello {
                version,
                session_id,
                server_nonce_b64,
                kem_enc_b64,
                kem_ct_b64,
                pairing_required,
            } => {
                version.zeroize();
                session_id.zeroize();
                server_nonce_b64.zeroize();
                kem_enc_b64.zeroize();
                kem_ct_b64.zeroize();
                pairing_required.zeroize();
            }
            Self::ConfirmPairing {
                session_id,
                sas_code,
            } => {
                session_id.zeroize();
                sas_code.zeroize();
            }
            Self::Encrypted {
                session_id,
                seq,
                nonce_b64,
                ct_b64,
            } => {
                session_id.zeroize();
                seq.zeroize();
                nonce_b64.zeroize();
                ct_b64.zeroize();
            }
            Self::Error { message, .. } => {
                message.zeroize();
            }
        }
    }
}

/// Typed requests sent to [`crate::AgentServer`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum AgentRequest {
    /// Query whether the daemon is unlocked and inspect active profile metadata.
    Status,
    /// Unlock the daemon using a passphrase, external device key, or configured OS protector.
    Unlock {
        /// Unlock credential.
        method: UnlockMethod,
        /// Optional profile DID to activate upon unlock.
        #[serde(default)]
        profile_did: Option<String>,
        /// Optional idle TTL override in seconds.
        #[serde(default)]
        idle_ttl_secs: Option<u64>,
    },
    /// Lock the daemon immediately and zeroize all unlocked keys, views, and caches.
    Lock,
    /// List account profiles stored in the unlocked keyring.
    ListProfiles,
    /// Switch the active account profile to `did`.
    SwitchProfile {
        /// Target account DID.
        did: String,
    },
    /// List vaults accessible to the active profile.
    ListVaults,
    /// Resolve a vault name or `at:space/...` reference to one vault.
    ResolveVault {
        /// Vault name or `at:space/...` reference.
        vault: String,
    },
    /// Search the encrypted local item index.
    SearchItems {
        /// Optional vault filter (`at:space/...` or vault name).
        #[serde(default)]
        vault: Option<String>,
        /// Case-insensitive substring query.
        query: String,
        /// Include archived items.
        #[serde(default)]
        include_archived: bool,
        /// Include trashed items.
        #[serde(default)]
        include_trashed: bool,
    },
    /// Read and evaluate a single decrypted item.
    GetItem {
        /// Vault name or `at:space/...` reference.
        vault: String,
        /// Item name or stable item ID.
        name_or_id: String,
    },
    /// Create or update an item in `vault`.
    PutItem {
        /// Vault name or `at:space/...` reference.
        vault: String,
        /// Item fields and metadata.
        item: PutItemPayload,
    },
    /// Compute the current RFC 6238 TOTP code for an item.
    GetTotp {
        /// Vault name or `at:space/...` reference.
        vault: String,
        /// Item name or stable item ID.
        name_or_id: String,
    },
    /// Copy a secret to the clipboard: marked concealed, wiped after 30
    /// seconds and on every lock. The browser cannot do either itself.
    CopySecret {
        /// The secret to copy.
        text: String,
    },
    /// Evaluate and return a vault's validated environment variables.
    EnvForVault {
        /// Vault name or `at:space/...` reference.
        vault: String,
    },
    /// Create a `WebAuthn` passkey in `vault` (as `#Passkey` or attached to `#Login`).
    CreatePasskey {
        /// Target vault name or `at:space/...` reference.
        vault: String,
        /// `WebAuthn` creation parameters.
        request: PasskeyCreatePayload,
    },
    /// Find and assert a `WebAuthn` passkey for `request.rp_id`.
    GetPasskeyAssertion {
        /// Optional vault restriction (`at:space/...` or vault name).
        #[serde(default)]
        vault: Option<String>,
        /// `WebAuthn` assertion parameters.
        request: PasskeyAssertionPayload,
    },
    /// Inspect or confirm a 6-digit SAS pairing code for Native Messaging.
    PairingCode {
        /// Pairing action.
        action: PairingCodeAction,
    },
    /// Request or check explicit user approval for a sensitive action.
    ApproveAction {
        /// Action kind.
        action: ActionKind,
        /// Human-readable summary shown to the user.
        summary: String,
        /// Optional browser/caller origin.
        #[serde(default)]
        origin: Option<String>,
        /// Optional vault reference.
        #[serde(default)]
        vault: Option<String>,
        /// Optional item name or ID.
        #[serde(default)]
        item: Option<String>,
        /// Optional 6-digit confirmation code.
        #[serde(default)]
        confirm_code: Option<String>,
    },
    /// Lists unlocked active `#SshKey` identities visible to the SSH agent.
    ListSshIdentities,
    /// SSH agent signing request (`SSHSIG` when `namespace` is `Some`, or raw
    /// SSH wire signature otherwise).
    SshSign(SshSignPayload),
    /// Raw `OpenSSH` agent signing request preserving `SSH_AGENTC_SIGN_REQUEST`
    /// flags (such as `SSH_AGENT_RSA_SHA2_256` / `SSH_AGENT_RSA_SHA2_512`).
    SshSignRaw {
        /// Target SSH key item name, item ID, fingerprint, or base64 public blob.
        key_id: String,
        /// Base64-encoded challenge/payload to sign.
        data_b64: String,
        /// `OpenSSH` wire signature flags.
        #[serde(default)]
        flags: u32,
        /// Process a relay (the standalone SSH agent proxy) asks on behalf
        /// of. Honoured only from a trusted relay executable, and shown as
        /// unverified.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requested_by: Option<ForwardedPeer>,
    },
    /// Relayed E2E-encrypted Native Messaging frame from `dern-nmh`.
    NmhExchange {
        /// Validated caller extension origin.
        origin: String,
        /// Handshake or encrypted NMH wire frame.
        message: NmhWireMessage,
    },
}

impl std::fmt::Debug for AgentRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Status => f.write_str("AgentRequest::Status"),
            Self::Unlock {
                method,
                profile_did,
                idle_ttl_secs,
            } => f
                .debug_struct("AgentRequest::Unlock")
                .field("method", method)
                .field("profile_did", profile_did)
                .field("idle_ttl_secs", idle_ttl_secs)
                .finish(),
            Self::Lock => f.write_str("AgentRequest::Lock"),
            Self::ListProfiles => f.write_str("AgentRequest::ListProfiles"),
            Self::SwitchProfile { did } => f
                .debug_struct("AgentRequest::SwitchProfile")
                .field("did", did)
                .finish(),
            Self::ListVaults => f.write_str("AgentRequest::ListVaults"),
            Self::ResolveVault { vault } => f
                .debug_struct("AgentRequest::ResolveVault")
                .field("vault", vault)
                .finish(),
            Self::SearchItems {
                vault,
                query,
                include_archived,
                include_trashed,
            } => f
                .debug_struct("AgentRequest::SearchItems")
                .field("vault", vault)
                .field("query", query)
                .field("include_archived", include_archived)
                .field("include_trashed", include_trashed)
                .finish(),
            Self::GetItem { vault, name_or_id } => f
                .debug_struct("AgentRequest::GetItem")
                .field("vault", vault)
                .field("name_or_id", name_or_id)
                .finish(),
            Self::PutItem { vault, item } => f
                .debug_struct("AgentRequest::PutItem")
                .field("vault", vault)
                .field("item", item)
                .finish(),
            Self::GetTotp { vault, name_or_id } => f
                .debug_struct("AgentRequest::GetTotp")
                .field("vault", vault)
                .field("name_or_id", name_or_id)
                .finish(),
            Self::CopySecret { .. } => f.write_str("AgentRequest::CopySecret { .. }"),
            Self::EnvForVault { vault } => f
                .debug_struct("AgentRequest::EnvForVault")
                .field("vault", vault)
                .finish(),
            Self::CreatePasskey { vault, request } => f
                .debug_struct("AgentRequest::CreatePasskey")
                .field("vault", vault)
                .field("request", request)
                .finish(),
            Self::GetPasskeyAssertion { vault, request } => f
                .debug_struct("AgentRequest::GetPasskeyAssertion")
                .field("vault", vault)
                .field("request", request)
                .finish(),
            Self::PairingCode { action } => f
                .debug_struct("AgentRequest::PairingCode")
                .field("action", action)
                .finish(),
            Self::ApproveAction {
                action,
                summary,
                origin,
                vault,
                item,
                ..
            } => f
                .debug_struct("AgentRequest::ApproveAction")
                .field("action", action)
                .field("summary", summary)
                .field("origin", origin)
                .field("vault", vault)
                .field("item", item)
                .finish_non_exhaustive(),
            Self::ListSshIdentities => f.write_str("AgentRequest::ListSshIdentities"),
            Self::SshSign(p) => f.debug_tuple("AgentRequest::SshSign").field(p).finish(),
            Self::SshSignRaw { key_id, flags, .. } => f
                .debug_struct("AgentRequest::SshSignRaw")
                .field("key_id", key_id)
                .field("flags", flags)
                .finish_non_exhaustive(),
            Self::NmhExchange { origin, message } => f
                .debug_struct("AgentRequest::NmhExchange")
                .field("origin", origin)
                .field("message", message)
                .finish(),
        }
    }
}

impl Zeroize for AgentRequest {
    fn zeroize(&mut self) {
        match self {
            Self::Status
            | Self::Lock
            | Self::ListProfiles
            | Self::ListVaults
            | Self::ListSshIdentities => {}
            Self::Unlock {
                method,
                profile_did,
                idle_ttl_secs,
            } => {
                method.zeroize();
                profile_did.zeroize();
                idle_ttl_secs.zeroize();
            }
            Self::SwitchProfile { did } => did.zeroize(),
            Self::SearchItems {
                vault,
                query,
                include_archived,
                include_trashed,
            } => {
                vault.zeroize();
                query.zeroize();
                include_archived.zeroize();
                include_trashed.zeroize();
            }
            Self::GetItem { vault, name_or_id } | Self::GetTotp { vault, name_or_id } => {
                vault.zeroize();
                name_or_id.zeroize();
            }
            Self::PutItem { vault, item } => {
                vault.zeroize();
                item.zeroize();
            }
            Self::CopySecret { text } => text.zeroize(),
            Self::EnvForVault { vault } | Self::ResolveVault { vault } => vault.zeroize(),
            Self::CreatePasskey { vault, request } => {
                vault.zeroize();
                request.zeroize();
            }
            Self::GetPasskeyAssertion { vault, request } => {
                vault.zeroize();
                request.zeroize();
            }
            Self::PairingCode { action } => action.zeroize(),
            Self::ApproveAction {
                action,
                summary,
                origin,
                vault,
                item,
                confirm_code,
            } => {
                action.zeroize();
                summary.zeroize();
                origin.zeroize();
                vault.zeroize();
                item.zeroize();
                confirm_code.zeroize();
            }
            Self::SshSign(payload) => payload.zeroize(),
            Self::SshSignRaw {
                key_id,
                data_b64,
                flags,
                requested_by: _,
            } => {
                key_id.zeroize();
                data_b64.zeroize();
                flags.zeroize();
            }
            Self::NmhExchange { origin, message } => {
                origin.zeroize();
                message.zeroize();
            }
        }
    }
}

/// Typed responses returned by [`crate::AgentServer`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum AgentResponse {
    /// Generic success with no extra payload (for example `Lock` or `SwitchProfile`).
    Ok,
    /// Current daemon status.
    Status(AgentStatus),
    /// Stored multi-account profiles.
    Profiles {
        /// Account profiles in the unlocked keyring.
        profiles: Vec<ProfileInfo>,
        /// Currently active DID.
        active_did: Option<String>,
    },
    /// Accessible vaults.
    Vaults {
        /// Decrypted vault summaries.
        vaults: Vec<VaultSummary>,
    },
    /// Item index search hits.
    SearchResults {
        /// Matching non-secret metadata hits.
        items: Vec<ItemSearchResult>,
    },
    /// Decrypted and evaluated item detail.
    Item(ItemDetail),
    /// Confirmation of an item write.
    ItemSaved {
        /// Vault reference.
        vault: String,
        /// Written item identifier.
        item_id: String,
        /// New version number.
        version: u64,
    },
    /// Live TOTP code.
    Totp(TotpResult),
    /// Validated vault environment variables.
    Env(EnvResult),
    /// Created `WebAuthn` passkey result.
    PasskeyCreated(PasskeyCreatedResult),
    /// Signed `WebAuthn` passkey assertion result.
    PasskeyAssertion(PasskeyAssertionResult),
    /// Native Messaging pairing codes and confirmation state.
    Pairing {
        /// Pending or active pairing sessions.
        pending: Vec<PendingPairing>,
        /// Whether a confirmation operation succeeded.
        confirmed: bool,
    },
    /// Result of an explicit action approval query.
    Approval(ActionApproval),
    /// Unlocked SSH identities.
    SshIdentities {
        /// Non-secret public SSH identities.
        identities: Vec<SshIdentity>,
    },
    /// SSH signature result.
    SshSign(SshSignResult),
    /// Raw `OpenSSH` wire signature result.
    SshSignRaw {
        /// Base64-encoded SSH wire signature blob.
        signature_b64: String,
    },
    /// Relayed E2E Native Messaging wire response.
    NmhExchange(NmhWireMessage),
    /// Typed error response.
    Error {
        /// Machine-readable error category.
        code: AgentErrorCode,
        /// Human-readable error message.
        message: String,
    },
}

impl std::fmt::Debug for AgentResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ok => f.write_str("AgentResponse::Ok"),
            Self::Status(s) => f.debug_tuple("AgentResponse::Status").field(s).finish(),
            Self::Profiles {
                profiles,
                active_did,
            } => f
                .debug_struct("AgentResponse::Profiles")
                .field("count", &profiles.len())
                .field("active_did", active_did)
                .finish(),
            Self::Vaults { vaults } => f
                .debug_struct("AgentResponse::Vaults")
                .field("count", &vaults.len())
                .finish(),
            Self::SearchResults { items } => f
                .debug_struct("AgentResponse::SearchResults")
                .field("count", &items.len())
                .finish(),
            Self::Item(item) => f.debug_tuple("AgentResponse::Item").field(item).finish(),
            Self::ItemSaved {
                vault,
                item_id,
                version,
            } => f
                .debug_struct("AgentResponse::ItemSaved")
                .field("vault", vault)
                .field("item_id", item_id)
                .field("version", version)
                .finish(),
            Self::Totp(t) => f.debug_tuple("AgentResponse::Totp").field(t).finish(),
            Self::Env(e) => f.debug_tuple("AgentResponse::Env").field(e).finish(),
            Self::PasskeyCreated(p) => f
                .debug_tuple("AgentResponse::PasskeyCreated")
                .field(p)
                .finish(),
            Self::PasskeyAssertion(p) => f
                .debug_tuple("AgentResponse::PasskeyAssertion")
                .field(p)
                .finish(),
            Self::Pairing { pending, confirmed } => f
                .debug_struct("AgentResponse::Pairing")
                .field("count", &pending.len())
                .field("confirmed", confirmed)
                .finish(),
            Self::Approval(a) => f.debug_tuple("AgentResponse::Approval").field(a).finish(),
            Self::SshIdentities { identities } => f
                .debug_struct("AgentResponse::SshIdentities")
                .field("count", &identities.len())
                .finish(),
            Self::SshSign(s) => f.debug_tuple("AgentResponse::SshSign").field(s).finish(),
            Self::SshSignRaw { .. } => f.write_str("AgentResponse::SshSignRaw([REDACTED])"),
            Self::NmhExchange(m) => f
                .debug_tuple("AgentResponse::NmhExchange")
                .field(m)
                .finish(),
            Self::Error { code, message } => f
                .debug_struct("AgentResponse::Error")
                .field("code", code)
                .field("message", message)
                .finish(),
        }
    }
}

impl Zeroize for AgentResponse {
    fn zeroize(&mut self) {
        match self {
            Self::Ok | Self::Status(_) | Self::Error { .. } => {}
            Self::Profiles {
                profiles,
                active_did,
            } => {
                profiles.clear();
                active_did.zeroize();
            }
            Self::Vaults { vaults } => vaults.clear(),
            Self::SearchResults { items } => items.clear(),
            Self::Item(item) => item.zeroize(),
            Self::ItemSaved {
                vault,
                item_id,
                version,
            } => {
                vault.zeroize();
                item_id.zeroize();
                version.zeroize();
            }
            Self::Totp(totp) => totp.zeroize(),
            Self::Env(env) => env.zeroize(),
            Self::PasskeyCreated(pk) => pk.zeroize(),
            Self::PasskeyAssertion(pa) => pa.zeroize(),
            Self::Pairing { pending, confirmed } => {
                for p in pending.iter_mut() {
                    p.zeroize();
                }
                pending.clear();
                confirmed.zeroize();
            }
            Self::Approval(a) => a.zeroize(),
            Self::SshIdentities { identities } => identities.clear(),
            Self::SshSign(s) => s.zeroize(),
            Self::SshSignRaw { signature_b64 } => signature_b64.zeroize(),
            Self::NmhExchange(m) => m.zeroize(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ForwardedPeer, LockReason, MAX_FORWARDED_FIELD_BYTES};

    #[test]
    fn lock_reasons_convert_losslessly_where_both_sides_have_one() {
        for reason in [
            LockReason::Manual,
            LockReason::IdleTimeout,
            LockReason::SleepJump,
            LockReason::OsSleep,
            LockReason::OsScreenLock,
            LockReason::Shutdown,
        ] {
            let session = dern_session::LockReason::from(reason);
            assert_eq!(LockReason::try_from(session), Ok(reason));
        }
        for session in dern_session::LockReason::ALL {
            match LockReason::try_from(session) {
                Ok(reason) => assert_eq!(dern_session::LockReason::from(reason), session),
                Err(unmapped) => {
                    assert_eq!(unmapped, session);
                    assert!(matches!(
                        session,
                        dern_session::LockReason::Background
                            | dern_session::LockReason::AccountReset
                            | dern_session::LockReason::Purge
                    ));
                }
            }
        }
    }

    fn forwarded(executable: &str) -> ForwardedPeer {
        ForwardedPeer {
            pid: Some(1234),
            executable: Some(executable.to_owned()),
            process_name: None,
        }
    }

    #[test]
    fn forwarded_requester_accepts_an_ordinary_path() {
        let peer = forwarded("/usr/bin/ssh").to_peer_identity().unwrap();
        assert_eq!(
            peer.executable.as_deref(),
            Some(std::path::Path::new("/usr/bin/ssh"))
        );
        assert!(
            forwarded("/Applications/Visual Studio Code.app/Contents/MacOS/Electron")
                .to_peer_identity()
                .is_ok()
        );
    }

    #[test]
    fn forwarded_requester_refuses_text_that_could_hide_the_relay() {
        let padded = format!("/usr/bin/ssh{}", " x".repeat(MAX_FORWARDED_FIELD_BYTES));
        for hostile in [
            // Right-to-left override and isolate reorder the prompt.
            "/tmp/\u{202E}hss/nib/rsu/",
            "/usr/bin/ssh\u{2067}",
            // Zero-width and other format characters hide text.
            "/usr/bin/s\u{200B}sh",
            "/usr/bin/ssh\u{FEFF}",
            "/usr/bin/ssh\u{E0041}",
            // Line breaks, other whitespace and space padding.
            "/usr/bin/ssh\nApproved",
            "/usr/bin/ssh\u{2028}Approved",
            "/usr/bin/ssh\u{00A0}",
            "/usr/bin/ssh   ",
            "/usr/bin/ssh  (pid 1)",
            padded.as_str(),
            "",
        ] {
            assert!(
                forwarded(hostile).to_peer_identity().is_err(),
                "{hostile:?} must be refused"
            );
        }
    }

    #[test]
    fn forwarding_leaves_out_fields_the_agent_would_refuse() {
        let peer = crate::ipc::PeerIdentity {
            uid: Some(1000),
            gid: Some(1000),
            pid: Some(7),
            executable: Some("/tmp/\u{202E}evil".into()),
            process_name: Some("ssh".into()),
        };
        let forwarded = ForwardedPeer::from_peer(&peer);
        assert_eq!(forwarded.executable, None);
        assert_eq!(forwarded.process_name.as_deref(), Some("ssh"));
        assert!(forwarded.to_peer_identity().is_ok());
    }
}
