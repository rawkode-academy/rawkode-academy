//! Copying to the clipboard, with the policy in [`dern_session::clipboard`].
//!
//! The app registers a [`ClipboardSink`], a thin adapter over the platform
//! clipboard, and copies through [`DernClient::copy_item_field`],
//! [`DernClient::copy_secret`] and [`DernClient::copy_public`]. Rust, not
//! the app, decides whether a copy is a secret: a secret is written
//! sensitive and local-only and wiped after
//! [`SENSITIVE_CLIPBOARD_TTL_SECS`], on every lock and after the process
//! dies. The wipe only clears a clip that is not known to belong to someone
//! else.
//!
//! The [`ClipboardRecord`] of a live secret clip is persisted in the app's
//! private directory, so [`DernClient::expire_clipboard`] can still wipe it
//! from the alarm receiver or at process start. It holds no secret: only
//! the sink's opaque token and the deadline. It is written, with no token,
//! before the clip, so a process killed in between still leaves a record
//! whose wipe clears the clipboard.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dern_session::clipboard::{
    ClipboardKind, ClipboardPolicy, ClipboardRecord, DigestKey, Ownership,
    SENSITIVE_CLIPBOARD_TTL_SECS,
};
use dern_session::clock::{Clock, Moment, SystemClock};
use dern_session::fields::{FieldSpecification, is_secret_field, is_unrevealable};
use rand::RngCore as _;
use rand::rngs::OsRng;
use zeroize::Zeroizing;

use dern_core::vault::VaultRef;
use dern_core::view::VaultView;

use crate::items::types_of;
use crate::unlock_attempts::write_private;
use crate::{DernClient, DernError, ItemField, Result, locked};

/// Where the record of a live secret clip is kept, in `home`.
const FILE_NAME: &str = "clipboard-record.json";

/// The platform clipboard, as the app adapts it. Called from Rust's
/// threads, while Rust holds the client's clipboard state: a sink must not
/// call back into the client's clipboard methods. A sink reports a failure
/// by throwing: Rust then fails the copy, treats ownership as unknown, or
/// keeps the record of a clip it could not clear so the next wipe retries.
/// Whatever a sink throws reaches Rust as a [`ClipboardSinkError`], never as
/// a panic, so a failing clipboard cannot stop [`DernClient::lock`].
#[uniffi::export(with_foreign)]
pub trait ClipboardSink: Send + Sync {
    /// Puts `value` on the clipboard. When `sensitive`, marks it sensitive
    /// or concealed for the OS and its clipboard history (Android
    /// `EXTRA_IS_SENSITIVE`); when `local_only`, keeps it off other devices
    /// (iOS `localOnly`, no Universal Clipboard); when `expires_in_secs` is
    /// set, also asks the OS to expire it then where it can (iOS
    /// `expirationDate`). Returns an opaque token that identifies this clip
    /// later, such as the Android clip timestamp or the iOS `changeCount`.
    fn write(
        &self,
        value: String,
        sensitive: bool,
        local_only: bool,
        expires_in_secs: Option<u64>,
    ) -> std::result::Result<Option<String>, ClipboardSinkError>;

    /// Whether the clipboard still holds the clip `record` describes. When
    /// the platform cannot tell (Android 10+ hides the clip from background
    /// apps), answer [`ClipboardOwnership::Unknown`]: the wipe then clears.
    fn ownership(
        &self,
        record: ClipboardSinkRecord,
    ) -> std::result::Result<ClipboardOwnership, ClipboardSinkError>;

    /// Clears the clipboard.
    fn clear(&self) -> std::result::Result<(), ClipboardSinkError>;
}

/// A [`ClipboardSink`] call that failed.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum ClipboardSinkError {
    /// The platform clipboard refused, or the sink threw something else.
    #[error("{reason}")]
    Failed {
        /// What went wrong. Not `message`, which clashes with Kotlin's
        /// `Throwable.message`.
        reason: String,
    },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for ClipboardSinkError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed {
            reason: error.reason,
        }
    }
}

/// What the sink is told about a live secret clip.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ClipboardSinkRecord {
    /// The token [`ClipboardSink::write`] returned for it, or `None` when
    /// the process died before the sink answered.
    pub platform_token: Option<String>,
}

/// Who owns the clipboard now, as the sink sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ClipboardOwnership {
    /// It still holds the clip Dern wrote.
    Owned,
    /// The user or another app has replaced it.
    NotOwned,
    /// The platform cannot tell.
    Unknown,
}

impl From<ClipboardOwnership> for Ownership {
    fn from(ownership: ClipboardOwnership) -> Self {
        match ownership {
            ClipboardOwnership::Owned => Self::Owned,
            ClipboardOwnership::NotOwned => Self::NotOwned,
            ClipboardOwnership::Unknown => Self::Unknown,
        }
    }
}

/// A secret that is not an item field, copied with
/// [`DernClient::copy_secret`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SecretCopyKind {
    /// A pairing ticket.
    PairingTicket,
    /// Generator output.
    GeneratedSecret,
    /// A TOTP code.
    TotpCode,
    /// A Shamir share.
    ShamirShare,
}

impl From<SecretCopyKind> for ClipboardKind {
    fn from(kind: SecretCopyKind) -> Self {
        match kind {
            SecretCopyKind::PairingTicket => Self::PairingTicket,
            SecretCopyKind::GeneratedSecret => Self::GeneratedSecret,
            SecretCopyKind::TotpCode => Self::TotpCode,
            SecretCopyKind::ShamirShare => Self::ShamirShare,
        }
    }
}

/// How long a secret copy stays on the clipboard before Rust wipes it, in
/// seconds: one constant in `dern-session` for every platform, not a user
/// setting. Settings screens show this value and never their own.
#[uniffi::export]
#[must_use]
pub fn sensitive_clipboard_ttl_secs() -> u64 {
    SENSITIVE_CLIPBOARD_TTL_SECS
}

/// The live secret clip, for the countdown and "wipe now".
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ClipboardStatus {
    /// Seconds until the wipe, 0 when it is due, or `None` when no secret
    /// clip is live.
    pub expires_in_secs: Option<u64>,
}

/// The client's clipboard state, behind one mutex so copies and wipes run
/// one at a time.
pub(crate) struct ClipboardState {
    /// The live secret clip, read from disk on first use.
    record: Option<ClipboardRecord>,
    /// Whether `record` has been read from disk.
    loaded: bool,
    /// Keys the in-memory digest of a copied value; never persisted.
    key: DigestKey,
    pub(crate) clock: Arc<dyn Clock>,
}

impl ClipboardState {
    pub(crate) fn new() -> Self {
        let mut bytes = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(bytes.as_mut());
        Self {
            record: None,
            loaded: false,
            key: DigestKey::from_random_bytes(*bytes),
            clock: Arc::new(SystemClock),
        }
    }

    /// Reads the persisted record, once per client.
    fn load(&mut self, home: &Path) {
        if !self.loaded {
            self.record = read_record(&record_path(home), &self.key);
            self.loaded = true;
        }
    }

    fn status(&self, now: Moment) -> ClipboardStatus {
        ClipboardStatus {
            expires_in_secs: self.record.as_ref().map(|record| remaining(record, now)),
        }
    }
}

impl std::fmt::Debug for ClipboardState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipboardState")
            .field("record", &self.record)
            .field("loaded", &self.loaded)
            .finish_non_exhaustive()
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Registers the platform clipboard. Copies fail until one is
    /// registered; a later registration replaces it.
    pub fn register_clipboard_sink(&self, sink: Arc<dyn ClipboardSink>) {
        if let Ok(mut guard) = self.clipboard_sink.lock() {
            *guard = Some(sink);
        }
    }

    /// Copies the field `field` of the item `item` in `vault`. Rust reads
    /// the value and decides from the item's type whether it is a secret,
    /// so the app never holds it. A passkey's private key is never copied.
    /// A lock that lands while the copy runs fails it with the locked
    /// error: the value never reaches the clipboard after that lock's wipe.
    pub async fn copy_item_field(
        &self,
        vault: String,
        item: String,
        field: String,
    ) -> Result<ClipboardStatus> {
        let generation = self.lock_generation();
        let detail = self.item(vault, item).await?;
        if is_unrevealable(&detail.kind, &field) {
            return Err(DernError::new("a passkey's private key cannot be copied"));
        }
        let ItemField {
            key,
            value,
            derived,
        } = detail
            .fields
            .into_iter()
            .find(|candidate| candidate.key == field)
            .ok_or_else(|| DernError::new(format!("the item has no field {field:?}")))?;
        let value = Zeroizing::new(value);
        let spec = self
            .declared_specification(&detail.vault, &detail.kind, &key, derived)
            .await;
        let kind = field_copy_kind_spec(&detail.kind, &key, spec);
        self.copy(kind, value, Some(generation)).await
    }

    /// Copies field number `field` of custom section number `section` of
    /// the item `item` in `vault`, counted from 0 in the order `item`
    /// returns them. Rust reads the value, so the app never holds it, and a
    /// custom field is an open value: it is always copied as a secret. A
    /// passkey's private key is never copied, and a lock that lands while
    /// the copy runs fails it as [`Self::copy_item_field`] does.
    /// [`Self::copy_item_section_field_labelled`] also checks the position
    /// still holds the field the app showed.
    pub async fn copy_item_section_field(
        &self,
        vault: String,
        item: String,
        section: u32,
        field: u32,
    ) -> Result<ClipboardStatus> {
        self.copy_section_field(vault, item, section, field, None)
            .await
    }

    /// Copies custom field `field` of section `section`, as
    /// [`Self::copy_item_section_field`] does, only while that position
    /// still holds the field the app showed: section `section_title`, label
    /// `field_label`. A sync or a restore that moved the item's fields since
    /// the app read it fails the copy, rather than copying another value.
    pub async fn copy_item_section_field_labelled(
        &self,
        vault: String,
        item: String,
        section: u32,
        field: u32,
        section_title: String,
        field_label: String,
    ) -> Result<ClipboardStatus> {
        self.copy_section_field(
            vault,
            item,
            section,
            field,
            Some((section_title.as_str(), field_label.as_str())),
        )
        .await
    }

    /// Copies a secret that is not an item field: a pairing ticket,
    /// generator output, a TOTP code or a Shamir share. It is always written
    /// sensitive and local-only, and wiped after the TTL and on lock.
    pub async fn copy_secret(
        &self,
        kind: SecretCopyKind,
        value: String,
    ) -> Result<ClipboardStatus> {
        self.copy(kind.into(), Zeroizing::new(value), None).await
    }

    /// Copies a value that is not a secret, such as a URL or an account's
    /// trust anchor. A live secret clip keeps its record, so its wipe still
    /// runs; the sink then reports the clipboard as no longer Dern's.
    pub async fn copy_public(&self, value: String) -> Result<ClipboardStatus> {
        self.copy(ClipboardKind::Url, Zeroizing::new(value), None)
            .await
    }

    /// Wipes the live secret clip if its deadline has passed. The Android
    /// alarm receiver calls it, and every app start, so a clip outlives
    /// neither its TTL nor the process.
    pub async fn expire_clipboard(&self) -> ClipboardStatus {
        let mut state = self.clipboard.lock().await;
        state.load(&self.home);
        let now = state.clock.now();
        if state
            .record
            .as_ref()
            .is_some_and(|record| record.is_due(now))
        {
            self.wipe(&mut state, |record, ownership| {
                record.should_clear(ownership, now)
            });
        }
        state.status(now)
    }

    /// Wipes the live secret clip now, unless the user has replaced it.
    pub async fn clear_clipboard(&self) -> ClipboardStatus {
        let mut state = self.clipboard.lock().await;
        state.load(&self.home);
        self.wipe(&mut state, |_, ownership| {
            ClipboardRecord::should_clear_now(ownership)
        });
        let now = state.clock.now();
        state.status(now)
    }

    /// The live secret clip, for the countdown.
    pub async fn clipboard_status(&self) -> ClipboardStatus {
        let mut state = self.clipboard.lock().await;
        state.load(&self.home);
        let now = state.clock.now();
        state.status(now)
    }
}

impl DernClient {
    /// Wipes the live secret clip on lock, unless the user has replaced it.
    pub(crate) async fn wipe_clipboard_on_lock(&self) {
        self.clear_clipboard().await;
    }

    fn sink(&self) -> Option<Arc<dyn ClipboardSink>> {
        self.clipboard_sink
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    /// Writes `value` to the clipboard as `kind` says. With `generation`,
    /// the lock generation read before the value was, it refuses once a
    /// lock has run since.
    pub(crate) async fn copy(
        &self,
        kind: ClipboardKind,
        value: Zeroizing<String>,
        generation: Option<u64>,
    ) -> Result<ClipboardStatus> {
        let sink = self
            .sink()
            .ok_or_else(|| DernError::new("no clipboard is registered"))?;
        let write = ClipboardPolicy.write_for(kind);
        let mut state = self.clipboard.lock().await;
        // `lock()` bumps the generation before it takes this mutex to wipe.
        // So either this check sees the bump, or the wipe runs after this
        // copy and sees its record: no clip outlives a lock.
        if generation.is_some_and(|started| !self.unlocked_since(started)) {
            return Err(locked());
        }
        state.load(&self.home);
        let now = state.clock.now();
        if !write.sensitive {
            sink.write(value.to_string(), false, false, None)
                .map_err(|error| sink_failed(&error))?;
            return Ok(state.status(now));
        }
        let path = record_path(&self.home);
        // Persist the record before the clip exists, so no secret clip is
        // ever without one on disk. No token yet: the sink answers
        // "unknown" for it, and the wipe clears.
        let provisional = ClipboardRecord::new(&state.key, value.as_bytes(), None, now);
        save_record(&path, &provisional).map_err(|error| {
            DernError::new(format!("cannot record the clipboard wipe: {error}"))
        })?;
        state.record = Some(provisional);
        // Should the write fail, the provisional record stays: the clip may
        // have landed, and its wipe clears.
        let token = sink
            .write(
                value.to_string(),
                write.sensitive,
                write.local_only,
                write.expires_in_secs,
            )
            .map_err(|error| sink_failed(&error))?;
        let record = ClipboardRecord::new(&state.key, value.as_bytes(), token, now);
        // Should this save fail, the provisional record stays on disk, and
        // its wipe still clears.
        let _ = save_record(&path, &record);
        state.record = Some(record);
        Ok(state.status(now))
    }

    /// Asks the sink who owns the live clip, clears it when `clears` says
    /// so, and forgets the record unless no sink could be asked or the clear
    /// failed. A sink that cannot tell who owns the clip counts as
    /// [`Ownership::Unknown`], so the wipe still clears.
    fn wipe(
        &self,
        state: &mut ClipboardState,
        clears: impl FnOnce(&ClipboardRecord, Ownership) -> bool,
    ) {
        let Some(record) = state.record.as_ref() else {
            return;
        };
        // Without a sink the record stays, for the next app start.
        let Some(sink) = self.sink() else {
            return;
        };
        let ownership = sink
            .ownership(ClipboardSinkRecord {
                platform_token: record.platform_token().map(str::to_owned),
            })
            .map_or(Ownership::Unknown, Ownership::from);
        // A clip that could not be cleared keeps its record, so the next
        // wipe, on the alarm, at app start or on the next lock, retries.
        if clears(record, ownership) && sink.clear().is_err() {
            return;
        }
        // Cleared, or someone else's clip now: nothing left to wipe.
        state.record = None;
        let _ = std::fs::remove_file(record_path(&self.home));
    }

    /// Copies custom field `field` of section `section` of `item`, as a
    /// secret. With `expected`, only while that position holds the section
    /// title and field label given.
    async fn copy_section_field(
        &self,
        vault: String,
        item: String,
        section: u32,
        field: u32,
        expected: Option<(&str, &str)>,
    ) -> Result<ClipboardStatus> {
        let generation = self.lock_generation();
        let detail = self.item(vault, item).await?;
        let missing = || DernError::new("the item has no such custom field");
        let section = detail
            .sections
            .into_iter()
            .nth(usize::try_from(section).map_err(|_| missing())?)
            .ok_or_else(missing)?;
        let entry = section
            .fields
            .into_iter()
            .nth(usize::try_from(field).map_err(|_| missing())?)
            .ok_or_else(missing)?;
        let value = Zeroizing::new(entry.value);
        if let Some((title, label)) = expected
            && (section.title != title || entry.label != label)
        {
            return Err(DernError::new(
                "the item changed since it was opened: open it again to copy this field",
            ));
        }
        if crate::items::is_passkey_section_private_key(&section.title, &entry.label) {
            return Err(DernError::new("a passkey's private key cannot be copied"));
        }
        let kind = if is_secret_field(&detail.kind, &entry.label, FieldSpecification::Open) {
            ClipboardKind::SecretField
        } else {
            ClipboardKind::PublicField
        };
        self.copy(kind, value, Some(generation)).await
    }

    /// Whether the item type `kind` in `vault` declares `key` secret, read
    /// from the copy of the vault this device holds, with no network round
    /// trip. `None` when the vault's types are read but do not declare this
    /// type or field. When the types cannot be read, `Some(true)`: a failed
    /// lookup never lets the key allowlist make a declared secret public.
    async fn declared_specification(
        &self,
        vault: &str,
        kind: &str,
        key: &str,
        derived: bool,
    ) -> FieldSpecification {
        let Some(view) = self.cached_view(vault).await else {
            return FieldSpecification::Declared {
                secret: true,
                derived,
            };
        };
        let Some(info) = types_of(&view).into_iter().find(|info| info.kind == kind) else {
            return if derived {
                FieldSpecification::Declared {
                    secret: false,
                    derived: true,
                }
            } else {
                FieldSpecification::Unknown
            };
        };
        if info.open {
            return FieldSpecification::Open;
        }
        let declared_secret = info
            .fields
            .into_iter()
            .find(|spec| spec.key == key)
            .map(|spec| spec.secret);
        match (derived, declared_secret) {
            (true, secret) => FieldSpecification::Declared {
                secret: secret.unwrap_or(false),
                derived: true,
            },
            (false, Some(secret)) => FieldSpecification::Declared {
                secret,
                derived: false,
            },
            (false, None) => FieldSpecification::Unknown,
        }
    }

    /// Whether the field `key` of an item of type `kind` in `vault` is
    /// secret, by the same rule a copy of it follows.
    pub(crate) async fn field_is_secret(
        &self,
        vault: &str,
        kind: &str,
        key: &str,
        derived: bool,
    ) -> bool {
        let spec = self.declared_specification(vault, kind, key, derived).await;
        field_copy_kind_spec(kind, key, spec) == ClipboardKind::SecretField
    }

    /// The copy of `vault` this device holds, or `None` when it holds none
    /// or it cannot be opened.
    async fn cached_view(&self, vault: &str) -> Option<VaultView> {
        let engine = self.engine().await.ok()?;
        let vault = VaultRef::parse(vault).ok()?;
        engine.open_cached(&vault).await.ok().flatten()
    }
}

fn sink_failed(error: &ClipboardSinkError) -> DernError {
    DernError::new(format!("cannot write to the clipboard: {error}"))
}

/// What kind of copy the field `key` of an item of type `kind` is.
/// `declared_secret` is whether the type marks it secret, when the type
/// declares it.
fn field_copy_kind_spec(kind: &str, key: &str, specification: FieldSpecification) -> ClipboardKind {
    if is_secret_field(kind, key, specification) {
        ClipboardKind::SecretField
    } else {
        ClipboardKind::PublicField
    }
}

/// What kind of copy the field `key` of an item of type `kind` is.
/// `declared_secret` is whether the type marks it secret, when the type
/// declares it.
#[cfg_attr(not(test), allow(dead_code))] // Test helper preserving the legacy matrix signature.
fn field_copy_kind(
    kind: &str,
    key: &str,
    derived: bool,
    declared_secret: Option<bool>,
) -> ClipboardKind {
    let specification = match (derived, declared_secret) {
        (true, secret) => FieldSpecification::Declared {
            secret: secret.unwrap_or(false),
            derived: true,
        },
        (false, Some(secret)) => FieldSpecification::Declared {
            secret,
            derived: false,
        },
        (false, None) => FieldSpecification::Unknown,
    };
    field_copy_kind_spec(kind, key, specification)
}

/// Seconds until `record` is due at `now`, 0 once it is.
fn remaining(record: &ClipboardRecord, now: Moment) -> u64 {
    if record.is_due(now) {
        return 0;
    }
    match (record.deadline().boot, now.boot) {
        (Some(deadline), Some(boot)) => deadline
            .saturating_sub(boot)
            .min(SENSITIVE_CLIPBOARD_TTL_SECS),
        _ => 0,
    }
}

fn record_path(home: &Path) -> PathBuf {
    home.join(FILE_NAME)
}

/// The persisted record. A file that cannot be read back still stands for
/// a live clip: it reads as one that is due, with no token, so its wipe
/// clears the clipboard.
fn read_record(path: &Path, key: &DigestKey) -> Option<ClipboardRecord> {
    match std::fs::read(path) {
        Ok(raw) => Some(serde_json::from_slice(&raw).unwrap_or_else(|_| {
            ClipboardRecord::new(
                key,
                &[],
                None,
                Moment {
                    wall: 0,
                    boot: None,
                },
            )
        })),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some(ClipboardRecord::new(
            key,
            &[],
            None,
            Moment {
                wall: 0,
                boot: None,
            },
        )),
    }
}

fn save_record(path: &Path, record: &ClipboardRecord) -> std::io::Result<()> {
    let raw = serde_json::to_vec(record)?;
    let staged = path.with_extension("json.tmp");
    write_private(&staged, &raw)?;
    std::fs::rename(&staged, path)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex as StandardMutex;

    use dern_core::crypto::{SymmetricKey, VerifyingKey};
    use dern_core::device::{DeviceEvent, DeviceState};
    use dern_core::engine::{Engine, RichItemInput};
    use dern_core::fsm::StateMachine as _;
    use dern_core::item::{CustomField, CustomFieldKind, CustomSection, ItemType};
    use dern_core::keys::{DeviceKind, LocalIdentity};
    use dern_core::ports::memory::MemoryNetwork;
    use dern_core::ports::{Directory as _, SpacePolicy, SystemClock, VaultTransport as _};
    use dern_cue::CueEvaluator;
    use dern_session::clock::ManualClock;
    use dern_store::{AccountProfile, OAuthSession, SessionConfig, TursoTrustStore};

    use super::*;
    use crate::Protection;

    /// One call to [`ClipboardSink::write`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Write {
        value: String,
        sensitive: bool,
        local_only: bool,
        expires_in_secs: Option<u64>,
    }

    /// A clipboard that records what it is asked and answers ownership as
    /// told. While `failing`, every call throws, as Android's
    /// `ClipboardManager` can.
    struct MockSink {
        writes: StandardMutex<Vec<Write>>,
        asked: StandardMutex<Vec<ClipboardSinkRecord>>,
        clears: StandardMutex<u32>,
        ownership: StandardMutex<ClipboardOwnership>,
        failing: StandardMutex<bool>,
    }

    impl MockSink {
        fn new(ownership: ClipboardOwnership) -> Arc<Self> {
            Arc::new(Self {
                writes: StandardMutex::new(Vec::new()),
                asked: StandardMutex::new(Vec::new()),
                clears: StandardMutex::new(0),
                ownership: StandardMutex::new(ownership),
                failing: StandardMutex::new(false),
            })
        }

        fn fail(&self, failing: bool) {
            *self.failing.lock().unwrap() = failing;
        }

        fn check(&self) -> std::result::Result<(), ClipboardSinkError> {
            if *self.failing.lock().unwrap() {
                return Err(ClipboardSinkError::Failed {
                    reason: "SecurityException".into(),
                });
            }
            Ok(())
        }

        fn writes(&self) -> Vec<Write> {
            self.writes.lock().unwrap().clone()
        }

        fn last_write(&self) -> Write {
            self.writes().last().cloned().expect("a write")
        }

        fn clears(&self) -> u32 {
            *self.clears.lock().unwrap()
        }

        fn asked(&self) -> Vec<ClipboardSinkRecord> {
            self.asked.lock().unwrap().clone()
        }

        fn answer(&self, ownership: ClipboardOwnership) {
            *self.ownership.lock().unwrap() = ownership;
        }
    }

    impl ClipboardSink for MockSink {
        fn write(
            &self,
            value: String,
            sensitive: bool,
            local_only: bool,
            expires_in_secs: Option<u64>,
        ) -> std::result::Result<Option<String>, ClipboardSinkError> {
            self.check()?;
            let mut writes = self.writes.lock().unwrap();
            writes.push(Write {
                value,
                sensitive,
                local_only,
                expires_in_secs,
            });
            Ok(Some(format!("clip-{}", writes.len())))
        }

        fn ownership(
            &self,
            record: ClipboardSinkRecord,
        ) -> std::result::Result<ClipboardOwnership, ClipboardSinkError> {
            self.asked.lock().unwrap().push(record);
            self.check()?;
            Ok(*self.ownership.lock().unwrap())
        }

        fn clear(&self) -> std::result::Result<(), ClipboardSinkError> {
            self.check()?;
            *self.clears.lock().unwrap() += 1;
            Ok(())
        }
    }

    /// A client in `home` on `clock`, with `sink` registered.
    async fn client_with(
        home: &Path,
        clock: &Arc<ManualClock>,
        sink: &Arc<MockSink>,
    ) -> Arc<DernClient> {
        let client = DernClient::new(home.to_string_lossy().into_owned());
        client.clipboard.lock().await.clock = Arc::clone(clock) as Arc<dyn Clock>;
        client.register_clipboard_sink(Arc::clone(sink) as Arc<dyn ClipboardSink>);
        client
    }

    #[test]
    fn the_settings_screens_read_the_ttl_from_dern_session() {
        assert_eq!(sensitive_clipboard_ttl_secs(), SENSITIVE_CLIPBOARD_TTL_SECS);
        assert_eq!(sensitive_clipboard_ttl_secs(), 30);
    }

    #[tokio::test]
    async fn the_ttl_comes_from_dern_session() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;

        let status = client
            .copy_secret(SecretCopyKind::GeneratedSecret, "correct horse".into())
            .await
            .unwrap();
        assert_eq!(status.expires_in_secs, Some(SENSITIVE_CLIPBOARD_TTL_SECS));
        assert_eq!(
            sink.last_write().expires_in_secs,
            Some(SENSITIVE_CLIPBOARD_TTL_SECS)
        );

        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS - 1);
        assert_eq!(client.expire_clipboard().await.expires_in_secs, Some(1));
        assert_eq!(sink.clears(), 0, "not before the deadline");

        clock.advance(1);
        assert_eq!(client.expire_clipboard().await.expires_in_secs, None);
        assert_eq!(sink.clears(), 1);
        assert!(!record_path(home.path()).exists());
    }

    #[tokio::test]
    async fn the_wipe_clears_an_owned_or_unknown_clip_never_a_replaced_one() {
        for (ownership, cleared) in [
            (ClipboardOwnership::Owned, 1),
            (ClipboardOwnership::Unknown, 1),
            (ClipboardOwnership::NotOwned, 0),
        ] {
            let home = tempfile::tempdir().unwrap();
            let clock = Arc::new(ManualClock::new());
            let sink = MockSink::new(ownership);
            let client = client_with(home.path(), &clock, &sink).await;
            client
                .copy_secret(SecretCopyKind::TotpCode, "123456".into())
                .await
                .unwrap();
            clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
            client.expire_clipboard().await;
            assert_eq!(sink.clears(), cleared, "{ownership:?}");
            assert_eq!(
                sink.asked(),
                vec![ClipboardSinkRecord {
                    platform_token: Some("clip-1".into()),
                }]
            );
            // Either way the record is gone: nothing is left to wipe.
            assert_eq!(client.clipboard_status().await.expires_in_secs, None);
            assert!(!record_path(home.path()).exists());
        }
    }

    #[tokio::test]
    async fn the_wipe_runs_on_every_lock() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Unknown);
        let client = client_with(home.path(), &clock, &sink).await;
        for round in 1..=3 {
            client
                .copy_secret(SecretCopyKind::ShamirShare, format!("share-{round}"))
                .await
                .unwrap();
            // Long before the deadline: a lock does not wait for it.
            client.lock().await;
            assert_eq!(sink.clears(), round);
            assert_eq!(client.clipboard_status().await.expires_in_secs, None);
        }
        // A lock with no live clip touches nothing.
        client.lock().await;
        assert_eq!(sink.clears(), 3);
        assert_eq!(sink.asked().len(), 3);

        // A lock spares a clip the user has since replaced.
        client
            .copy_secret(SecretCopyKind::TotpCode, "654321".into())
            .await
            .unwrap();
        sink.answer(ClipboardOwnership::NotOwned);
        client.lock().await;
        assert_eq!(sink.clears(), 3);
        assert_eq!(client.clipboard_status().await.expires_in_secs, None);
    }

    #[tokio::test]
    async fn a_restarted_client_clears_an_expired_clip() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Unknown);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::GeneratedSecret, "hunter2".into())
            .await
            .unwrap();
        // The process dies.
        drop(client);
        let raw = std::fs::read_to_string(record_path(home.path())).unwrap();
        assert!(!raw.contains("hunter2"), "{raw}");
        assert!(!raw.contains("digest"), "{raw}");

        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
        let restarted_sink = MockSink::new(ClipboardOwnership::Unknown);
        let restarted = client_with(home.path(), &clock, &restarted_sink).await;
        assert_eq!(restarted.clipboard_status().await.expires_in_secs, Some(0));
        assert_eq!(restarted.expire_clipboard().await.expires_in_secs, None);
        assert_eq!(restarted_sink.clears(), 1);
        assert_eq!(
            restarted_sink.asked(),
            vec![ClipboardSinkRecord {
                platform_token: Some("clip-1".into()),
            }]
        );
    }

    #[tokio::test]
    async fn a_restart_before_the_deadline_keeps_the_countdown() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::TotpCode, "000111".into())
            .await
            .unwrap();
        drop(client);
        clock.advance(10);
        let restarted = client_with(home.path(), &clock, &sink).await;
        assert_eq!(restarted.expire_clipboard().await.expires_in_secs, Some(20));
        assert_eq!(sink.clears(), 0);
        // A reboot makes it due at once: the wipe may come early, never late.
        clock.reboot(5, 1);
        assert_eq!(restarted.expire_clipboard().await.expires_in_secs, None);
        assert_eq!(sink.clears(), 1);
    }

    #[tokio::test]
    async fn an_unreadable_record_still_wipes() {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(record_path(home.path()), b"not json").unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Unknown);
        let client = client_with(home.path(), &clock, &sink).await;
        assert_eq!(client.expire_clipboard().await.expires_in_secs, None);
        assert_eq!(sink.clears(), 1);
        assert_eq!(
            sink.asked(),
            vec![ClipboardSinkRecord {
                platform_token: None,
            }]
        );
    }

    #[tokio::test]
    async fn without_a_sink_copies_fail_and_the_record_waits() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let client = DernClient::new(home.path().to_string_lossy().into_owned());
        assert!(
            client
                .copy_secret(SecretCopyKind::TotpCode, "123456".into())
                .await
                .is_err()
        );

        let sink = MockSink::new(ClipboardOwnership::Unknown);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::TotpCode, "123456".into())
            .await
            .unwrap();
        drop(client);
        // A process that has not registered its sink yet keeps the record.
        let unregistered = DernClient::new(home.path().to_string_lossy().into_owned());
        unregistered.lock().await;
        assert!(record_path(home.path()).exists());
        let restarted = client_with(home.path(), &clock, &sink).await;
        restarted.lock().await;
        assert_eq!(sink.clears(), 1);
    }

    #[tokio::test]
    async fn every_non_field_secret_is_sensitive_and_local_only() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        for kind in [
            SecretCopyKind::PairingTicket,
            SecretCopyKind::GeneratedSecret,
            SecretCopyKind::TotpCode,
            SecretCopyKind::ShamirShare,
        ] {
            client.copy_secret(kind, "value".into()).await.unwrap();
            assert_eq!(
                sink.last_write(),
                Write {
                    value: "value".into(),
                    sensitive: true,
                    local_only: true,
                    expires_in_secs: Some(SENSITIVE_CLIPBOARD_TTL_SECS),
                },
                "{kind:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_pairing_ticket_is_always_sensitive_and_local_only() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        // Before set-up, while locked, and after a public copy alike.
        client
            .copy_public("https://example.com".into())
            .await
            .unwrap();
        client
            .copy_secret(SecretCopyKind::PairingTicket, "dern-pair:ticket".into())
            .await
            .unwrap();
        let write = sink.last_write();
        assert!(write.sensitive && write.local_only, "{write:?}");
        assert_eq!(write.expires_in_secs, Some(SENSITIVE_CLIPBOARD_TTL_SECS));
        assert_eq!(
            client.clipboard_status().await.expires_in_secs,
            Some(SENSITIVE_CLIPBOARD_TTL_SECS)
        );
    }

    #[tokio::test]
    async fn a_public_copy_is_neither_sensitive_nor_wiped() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        let status = client
            .copy_public("did:plc:trustanchor".into())
            .await
            .unwrap();
        assert_eq!(status.expires_in_secs, None);
        assert_eq!(
            sink.last_write(),
            Write {
                value: "did:plc:trustanchor".into(),
                sensitive: false,
                local_only: false,
                expires_in_secs: None,
            }
        );
        assert!(!record_path(home.path()).exists());
        client.lock().await;
        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
        client.expire_clipboard().await;
        assert_eq!(sink.clears(), 0);
        assert_eq!(sink.asked(), Vec::new());
    }

    /// `ClipboardWipeTest` from the Flutter Android app, against the record
    /// logic: the sink answers what Android's clip timestamp says.
    #[tokio::test]
    async fn clipboard_wipe_test_cases() {
        // Our own clip, still on the clipboard: cleared.
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::GeneratedSecret, "secret".into())
            .await
            .unwrap();
        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
        client.expire_clipboard().await;
        assert_eq!(sink.clears(), 1, "own clip");

        // An unreadable clip after the process restarted: cleared, so the
        // secret is never left behind.
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::GeneratedSecret, "secret".into())
            .await
            .unwrap();
        drop(client);
        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
        let background = MockSink::new(ClipboardOwnership::Unknown);
        let restarted = client_with(home.path(), &clock, &background).await;
        restarted.expire_clipboard().await;
        assert_eq!(background.clears(), 1, "unreadable clip after restart");

        // A later clip from another app: kept.
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::GeneratedSecret, "secret".into())
            .await
            .unwrap();
        sink.answer(ClipboardOwnership::NotOwned);
        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
        client.expire_clipboard().await;
        client.lock().await;
        assert_eq!(sink.clears(), 0, "later clip from another app");
    }

    #[test]
    fn field_kinds_follow_dern_session() {
        let secret = ClipboardKind::SecretField;
        let public = ClipboardKind::PublicField;
        assert_eq!(
            field_copy_kind("#CreditCard", "number", false, Some(false)),
            secret
        );
        assert_eq!(
            field_copy_kind("#CreditCard", "number", false, None),
            secret
        );
        assert_eq!(
            field_copy_kind("#CreditCard", "holder", false, Some(false)),
            public
        );
        assert_eq!(field_copy_kind("#Env", "PUBLIC_URL", false, None), secret);
        assert_eq!(field_copy_kind("#Login", "url", false, Some(false)), public);
        assert_eq!(field_copy_kind("#Login", "url", false, Some(true)), secret);
        assert_eq!(field_copy_kind("#Database", "url", true, None), secret);
        assert_eq!(
            field_copy_kind("#Login", "password", false, Some(false)),
            secret
        );
        // A key the allowlist covers stays secret when the type says so, as
        // it does when the type lookup fails.
        assert_eq!(
            field_copy_kind("#Login", "username", false, Some(true)),
            secret
        );
        assert_eq!(
            field_copy_kind("#Login", "username", false, Some(false)),
            public
        );
    }

    #[tokio::test]
    async fn a_failing_sink_does_not_stop_a_lock_and_the_wipe_retries() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        client
            .copy_secret(SecretCopyKind::TotpCode, "123456".into())
            .await
            .unwrap();

        // The clipboard throws: the lock still finishes, and the clip it
        // could not clear keeps its record.
        sink.fail(true);
        client.lock().await;
        assert_eq!(sink.clears(), 0);
        assert!(record_path(home.path()).exists());
        assert_eq!(
            client.clipboard_status().await.expires_in_secs,
            Some(SENSITIVE_CLIPBOARD_TTL_SECS)
        );

        // A failed write fails the copy, and its provisional record stays.
        assert!(
            client
                .copy_secret(SecretCopyKind::GeneratedSecret, "hunter2".into())
                .await
                .is_err()
        );
        assert!(
            client
                .copy_public("https://example.com".into())
                .await
                .is_err()
        );
        assert!(record_path(home.path()).exists());

        // The next wipe retries once the clipboard works again.
        sink.fail(false);
        client.lock().await;
        assert_eq!(sink.clears(), 1);
        assert!(!record_path(home.path()).exists());
        assert_eq!(client.clipboard_status().await.expires_in_secs, None);
    }

    /// A sink that throws only when asked who owns the clip still gets the
    /// clip cleared: the wipe treats it as [`Ownership::Unknown`].
    #[tokio::test]
    async fn an_ownership_failure_counts_as_unknown() {
        struct NoOwnership(Arc<MockSink>);
        impl ClipboardSink for NoOwnership {
            fn write(
                &self,
                value: String,
                sensitive: bool,
                local_only: bool,
                expires_in_secs: Option<u64>,
            ) -> std::result::Result<Option<String>, ClipboardSinkError> {
                self.0.write(value, sensitive, local_only, expires_in_secs)
            }

            fn ownership(
                &self,
                _: ClipboardSinkRecord,
            ) -> std::result::Result<ClipboardOwnership, ClipboardSinkError> {
                Err(ClipboardSinkError::Failed {
                    reason: "hidden from background apps".into(),
                })
            }

            fn clear(&self) -> std::result::Result<(), ClipboardSinkError> {
                self.0.clear()
            }
        }

        let home = tempfile::tempdir().unwrap();
        let sink = MockSink::new(ClipboardOwnership::NotOwned);
        let client = DernClient::new(home.path().to_string_lossy().into_owned());
        client.register_clipboard_sink(Arc::new(NoOwnership(Arc::clone(&sink))));
        client
            .copy_secret(SecretCopyKind::ShamirShare, "share".into())
            .await
            .unwrap();
        client.lock().await;
        assert_eq!(sink.clears(), 1);
        assert!(!record_path(home.path()).exists());
    }

    #[tokio::test]
    async fn a_copy_that_read_its_value_before_a_lock_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new());
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let client = client_with(home.path(), &clock, &sink).await;
        let generation = client.lock_generation();
        client.lock().await;
        let refused = client
            .copy(
                ClipboardKind::SecretField,
                Zeroizing::new("4111 1111 1111 1111".into()),
                Some(generation),
            )
            .await;
        assert!(refused.is_err());
        assert_eq!(sink.writes(), Vec::new());
        assert!(!record_path(home.path()).exists());
        assert_eq!(client.clipboard_status().await.expires_in_secs, None);
    }

    /// A client unlocked offline on an account with one vault holding
    /// `items`, with `sink` registered. Returns the vault.
    async fn unlocked_client_with_items(
        home: &Path,
        sink: &Arc<MockSink>,
        items: Vec<RichItemInput>,
    ) -> (Arc<DernClient>, String) {
        let net = MemoryNetwork::new();
        let did = "did:plc:clipboardaliceaaaaaaaaaa";
        let (engine, _) = Engine::test_account(
            net.client(did, "alice.test"),
            TursoTrustStore::open(&home.join("seed.db"), &SymmetricKey::generate())
                .await
                .unwrap(),
            SystemClock,
            "laptop",
        )
        .await
        .unwrap();
        let engine = engine.with_evaluator(Arc::new(CueEvaluator));
        let vault = engine
            .create_vault("Clipboard", SpacePolicy::Members, None)
            .await
            .unwrap();
        for item in items {
            engine.put_rich_item(&vault, item).await.unwrap();
        }
        let records = net
            .client(did, "alice.test")
            .account_records(did)
            .await
            .unwrap();
        let pinned = VerifyingKey::from_bytes(&records.root.as_ref().unwrap().root_key).unwrap();
        let snapshot = net
            .client(did, "alice.test")
            .snapshot(&vault, None)
            .await
            .unwrap();

        let client = DernClient::new(home.join("client").to_string_lossy().into_owned());
        client.register_clipboard_sink(Arc::clone(sink) as Arc<dyn ClipboardSink>);
        let protection = Protection::Passphrase {
            passphrase: "pass".into(),
        };
        let mut contents = client.keyring(&protection).unwrap().load().unwrap();
        let device = engine.identity().device.clone();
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
            name: "phone".into(),
            account: None,
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: crate::PLC.into(),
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
                Some(identity),
                state,
                Some(session),
            ))
            .unwrap();
        contents.switch_profile(did).unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            store.pin_root(did, &pinned).await.unwrap();
            store.cache_account(did, &records).await.unwrap();
            store.remember_vault(&vault).await.unwrap();
            store.cache_snapshot(&snapshot).await.unwrap();
        }
        client
            .keyring(&protection)
            .unwrap()
            .save(&contents)
            .unwrap();
        client.unlock(protection).await.unwrap();
        (client, vault.to_string())
    }

    fn rich_item(name: &str, kind: &str, fields: &[(&str, &str)]) -> RichItemInput {
        RichItemInput {
            name: name.into(),
            kind: ItemType::parse(kind).unwrap(),
            fields: fields
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<BTreeMap<_, _>>(),
            notes: None,
            tags: vec![],
            favorite: false,
            archived: false,
            urls: vec![],
            sections: vec![],
            attachments: vec![],
        }
    }

    #[tokio::test]
    async fn copy_item_field_decides_sensitivity_in_rust() {
        let home = tempfile::tempdir().unwrap();
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let (client, vault) = unlocked_client_with_items(
            home.path(),
            &sink,
            vec![
                rich_item(
                    "Visa",
                    "#CreditCard",
                    &[
                        ("holder", "Alice Example"),
                        ("number", "4111 1111 1111 1111"),
                        ("expiry", "12/30"),
                        ("cvc", "123"),
                    ],
                ),
                rich_item(
                    "Service env",
                    "#Env",
                    &[("PUBLIC_URL", "https://service.example")],
                ),
                rich_item(
                    "Forge",
                    "#Login",
                    &[
                        ("username", "alice"),
                        ("password", "hunter2-hunter2"),
                        ("url", "https://forge.example"),
                    ],
                ),
            ],
        )
        .await;

        let copy = |item: &str, field: &str| {
            let client = Arc::clone(&client);
            let vault = vault.clone();
            let (item, field) = (item.to_owned(), field.to_owned());
            async move { client.copy_item_field(vault, item, field).await }
        };

        copy("Visa", "number").await.unwrap();
        let write = sink.last_write();
        assert_eq!(write.value, "4111 1111 1111 1111");
        assert!(
            write.sensitive && write.local_only,
            "card number: {write:?}"
        );
        assert_eq!(write.expires_in_secs, Some(SENSITIVE_CLIPBOARD_TTL_SECS));

        copy("Service env", "PUBLIC_URL").await.unwrap();
        let write = sink.last_write();
        assert!(
            write.sensitive && write.local_only,
            "open #Env value: {write:?}"
        );

        copy("Forge", "password").await.unwrap();
        assert!(sink.last_write().sensitive, "password");

        let before = client.clipboard_status().await;
        copy("Forge", "url").await.unwrap();
        let write = sink.last_write();
        assert_eq!(write.value, "https://forge.example");
        assert!(!write.sensitive && !write.local_only, "url: {write:?}");
        assert_eq!(write.expires_in_secs, None);
        // The earlier secret clip keeps its wipe.
        assert_eq!(client.clipboard_status().await, before);

        copy("Visa", "holder").await.unwrap();
        assert!(!sink.last_write().sensitive, "card holder");

        assert!(copy("Visa", "missing").await.is_err());
        let copies = sink.writes().len();

        // Locking wipes the live secret clip, and copying needs an unlock.
        client.lock().await;
        assert_eq!(sink.clears(), 1);
        assert!(copy("Visa", "number").await.is_err());
        assert_eq!(sink.writes().len(), copies);
    }

    fn with_section(
        mut item: RichItemInput,
        title: &str,
        fields: &[(&str, &str, CustomFieldKind)],
    ) -> RichItemInput {
        item.sections.push(CustomSection {
            title: title.into(),
            fields: fields
                .iter()
                .map(|(label, value, kind)| CustomField {
                    label: (*label).into(),
                    value: (*value).into(),
                    kind: *kind,
                })
                .collect(),
        });
        item
    }

    #[tokio::test]
    async fn a_custom_field_is_always_copied_as_a_secret() {
        let home = tempfile::tempdir().unwrap();
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let (client, vault) = unlocked_client_with_items(
            home.path(),
            &sink,
            vec![with_section(
                rich_item("Forge", "#Login", &[("username", "alice")]),
                "Extra",
                &[
                    ("Recovery code", "abcd-efgh", CustomFieldKind::Concealed),
                    ("username", "alice-admin", CustomFieldKind::Text),
                ],
            )],
        )
        .await;
        let copy = |section: u32, field: u32| {
            let client = Arc::clone(&client);
            let vault = vault.clone();
            async move {
                client
                    .copy_item_section_field(vault, "Forge".into(), section, field)
                    .await
            }
        };

        copy(0, 0).await.unwrap();
        let write = sink.last_write();
        assert_eq!(write.value, "abcd-efgh");
        assert!(write.sensitive && write.local_only, "concealed: {write:?}");
        assert_eq!(write.expires_in_secs, Some(SENSITIVE_CLIPBOARD_TTL_SECS));

        // A descriptive label does not make an open value public.
        copy(0, 1).await.unwrap();
        let write = sink.last_write();
        assert_eq!(write.value, "alice-admin");
        assert!(write.sensitive && write.local_only, "text: {write:?}");

        assert!(copy(0, 2).await.is_err());
        assert!(copy(1, 0).await.is_err());
        let copies = sink.writes().len();
        client.lock().await;
        assert!(copy(0, 0).await.is_err());
        assert_eq!(sink.writes().len(), copies);
    }

    #[tokio::test]
    async fn a_labelled_custom_field_copy_refuses_a_field_that_moved() {
        let home = tempfile::tempdir().unwrap();
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let (client, vault) = unlocked_client_with_items(
            home.path(),
            &sink,
            vec![with_section(
                rich_item("Forge", "#Login", &[("username", "alice")]),
                "Extra",
                &[
                    ("Recovery code", "abcd-efgh", CustomFieldKind::Concealed),
                    ("PIN", "1234", CustomFieldKind::Concealed),
                ],
            )],
        )
        .await;
        let copy = |field: u32, title: &str, label: &str| {
            let client = Arc::clone(&client);
            let vault = vault.clone();
            let (title, label) = (title.to_owned(), label.to_owned());
            async move {
                client
                    .copy_item_section_field_labelled(vault, "Forge".into(), 0, field, title, label)
                    .await
            }
        };

        copy(1, "Extra", "PIN").await.unwrap();
        let write = sink.last_write();
        assert_eq!(write.value, "1234");
        assert!(write.sensitive && write.local_only, "{write:?}");

        // The app showed "PIN" at 0: the item changed under it since.
        let copies = sink.writes().len();
        let refused = copy(0, "Extra", "PIN").await.unwrap_err();
        assert!(refused.to_string().contains("changed"), "{refused}");
        assert!(copy(1, "Other", "PIN").await.is_err());
        assert_eq!(sink.writes().len(), copies, "nothing else was copied");
    }

    #[tokio::test]
    async fn a_lock_during_copy_item_field_keeps_the_value_off_the_clipboard() {
        let home = tempfile::tempdir().unwrap();
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let (client, vault) = unlocked_client_with_items(
            home.path(),
            &sink,
            vec![rich_item(
                "Visa",
                "#CreditCard",
                &[("number", "4111 1111 1111 1111")],
            )],
        )
        .await;

        // Hold the clipboard state, so the copy reads the value and then
        // waits, as it would on a slow vault read, while the screen locks.
        let held = client.clipboard.lock().await;
        let copying = tokio::spawn({
            let client = Arc::clone(&client);
            async move {
                client
                    .copy_item_field(vault, "Visa".into(), "number".into())
                    .await
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let locking = tokio::spawn({
            let client = Arc::clone(&client);
            async move { client.lock().await }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        drop(held);
        locking.await.unwrap();
        let copied = copying.await.unwrap();

        assert!(copied.is_err(), "{copied:?}");
        assert_eq!(sink.writes(), Vec::new());
        assert!(!record_path(&home.path().join("client")).exists());
        assert_eq!(client.clipboard_status().await.expires_in_secs, None);
    }

    #[tokio::test]
    async fn a_field_is_secret_when_the_vault_types_cannot_be_read() {
        let home = tempfile::tempdir().unwrap();
        let sink = MockSink::new(ClipboardOwnership::Owned);
        let (client, vault) = unlocked_client_with_items(home.path(), &sink, vec![]).await;
        // A vault this device holds: the core #Login type declares
        // `username` public.
        assert_eq!(
            client
                .declared_specification(&vault, "#Login", "username", false)
                .await,
            FieldSpecification::Declared {
                secret: false,
                derived: false,
            }
        );
        // Open types classify even allowlisted keys like `username` as secret.
        assert_eq!(
            field_copy_kind_spec("#CustomEnv", "username", FieldSpecification::Open),
            ClipboardKind::SecretField
        );
        // A vault it holds no copy of, or no unlocked engine: secret.
        let (space, _) = vault.rsplit_once('/').unwrap();
        let unknown = format!("{space}/elsewhere");
        assert_ne!(unknown, vault);
        assert_eq!(
            client
                .declared_specification(&unknown, "#Login", "username", false)
                .await,
            FieldSpecification::Declared {
                secret: true,
                derived: false,
            }
        );
        client.lock().await;
        assert_eq!(
            client
                .declared_specification(&vault, "#Login", "username", false)
                .await,
            FieldSpecification::Declared {
                secret: true,
                derived: false,
            }
        );
    }
}
