//! Clipboard policy: what is copied as a secret, how long it stays, and
//! when the facade wipes it.
//!
//! A sensitive copy is marked sensitive or concealed for the OS, kept off
//! other devices, and wiped after [`SENSITIVE_CLIPBOARD_TTL_SECS`] (the same
//! on every platform and not a user setting), on every lock and after the
//! process dies. A wipe only clears a clip Dern still owns: once the user
//! has copied something else, it is left alone. When the platform cannot
//! say who owns the clip, the wipe clears it.
//!
//! The [`ClipboardRecord`] the facade persists holds no secret: only an
//! opaque platform token and the deadline. The digest of the copied value
//! lives in memory only and is keyed with a per-process key, so not even a
//! hash of a short secret such as a PIN or a TOTP code reaches disk.

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;
use zeroize::Zeroize;

use crate::clock::Moment;

/// How long a sensitive clip stays before it is wiped, in seconds.
pub const SENSITIVE_CLIPBOARD_TTL_SECS: u64 = 30;

/// What is being copied. The kind, not the caller, decides whether the copy
/// is sensitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardKind {
    /// An item field [`crate::fields::is_secret_field`] calls secret.
    SecretField,
    /// A pairing ticket.
    PairingTicket,
    /// Generator output.
    GeneratedSecret,
    /// A TOTP code.
    TotpCode,
    /// A Shamir share.
    ShamirShare,
    /// An item field that is not secret, such as a user name.
    PublicField,
    /// A URL.
    Url,
    /// An account's trust anchor.
    TrustAnchor,
}

impl ClipboardKind {
    /// Whether a copy of this kind is a secret: marked sensitive, kept on
    /// this device and wiped after the TTL and on lock.
    #[must_use]
    pub fn is_sensitive(self) -> bool {
        match self {
            Self::SecretField
            | Self::PairingTicket
            | Self::GeneratedSecret
            | Self::TotpCode
            | Self::ShamirShare => true,
            Self::PublicField | Self::Url | Self::TrustAnchor => false,
        }
    }
}

/// How the facade writes a copy of a given kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardWrite {
    /// Mark the clip sensitive or concealed for the OS and its clipboard
    /// history.
    pub sensitive: bool,
    /// Keep it off other devices (no Universal Clipboard, no cloud
    /// clipboard).
    pub local_only: bool,
    /// Wipe it after this many seconds, when sensitive.
    pub expires_in_secs: Option<u64>,
}

/// The clipboard policy.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClipboardPolicy;

impl ClipboardPolicy {
    /// The TTL of a sensitive clip, in seconds.
    #[must_use]
    pub fn ttl_secs(self) -> u64 {
        SENSITIVE_CLIPBOARD_TTL_SECS
    }

    /// How to write a copy of `kind`.
    #[must_use]
    pub fn write_for(self, kind: ClipboardKind) -> ClipboardWrite {
        let sensitive = kind.is_sensitive();
        ClipboardWrite {
            sensitive,
            local_only: sensitive,
            expires_in_secs: sensitive.then_some(SENSITIVE_CLIPBOARD_TTL_SECS),
        }
    }
}

/// Who owns the clipboard now, as the platform sink sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ownership {
    /// The clip is still the one Dern wrote.
    Owned,
    /// The user or another app has replaced it.
    NotOwned,
    /// The platform cannot tell (Android 10+ hides the clip from background
    /// apps, and a restarted process has no digest): the wipe clears it.
    Unknown,
}

/// A key for clipboard digests, made fresh in each process and never
/// persisted. The facade fills it from a CSPRNG.
pub struct DigestKey([u8; 32]);

impl DigestKey {
    /// A key from 32 random bytes.
    #[must_use]
    pub fn from_random_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// The keyed digest of `value`.
    #[must_use]
    pub fn digest(&self, value: &[u8]) -> ClipDigest {
        let mut hasher = Sha256::new();
        hasher.update(b"dern-clipboard-v1");
        hasher.update(self.0);
        hasher.update(value);
        ClipDigest(hasher.finalize().into())
    }
}

impl Drop for DigestKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl std::fmt::Debug for DigestKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DigestKey(..)")
    }
}

/// The keyed digest of a copied value.
#[derive(Clone, Copy)]
pub struct ClipDigest([u8; 32]);

impl ClipDigest {
    /// Whether two digests are equal, in constant time.
    #[must_use]
    pub fn matches(&self, other: &Self) -> bool {
        self.0.ct_eq(&other.0).into()
    }
}

impl std::fmt::Debug for ClipDigest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ClipDigest(..)")
    }
}

/// The record of a live sensitive clip. It holds no secret, so the facade
/// may persist it to wipe the clip after the process dies.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardRecord {
    /// The keyed digest of the value, in memory only.
    #[serde(skip)]
    digest: Option<ClipDigest>,
    /// What the platform sink returned for the write: the Android clip
    /// timestamp or the iOS `changeCount`. Opaque here.
    platform_token: Option<String>,
    /// The wall-clock reading of the deadline.
    deadline_wall: u64,
    /// The boot-clock reading of the deadline, when there is a boot clock.
    deadline_boot: Option<u64>,
}

impl ClipboardRecord {
    /// The record of a sensitive clip of `value` written at `now`, with the
    /// sink's `platform_token`.
    #[must_use]
    pub fn new(key: &DigestKey, value: &[u8], platform_token: Option<String>, now: Moment) -> Self {
        Self {
            digest: Some(key.digest(value)),
            platform_token,
            deadline_wall: now.wall.saturating_add(SENSITIVE_CLIPBOARD_TTL_SECS),
            deadline_boot: now
                .boot
                .map(|boot| boot.saturating_add(SENSITIVE_CLIPBOARD_TTL_SECS)),
        }
    }

    /// The sink's token for the write.
    #[must_use]
    pub fn platform_token(&self) -> Option<&str> {
        self.platform_token.as_deref()
    }

    /// The deadline, as a moment.
    #[must_use]
    pub fn deadline(&self) -> Moment {
        Moment {
            wall: self.deadline_wall,
            boot: self.deadline_boot,
        }
    }

    /// Who owns the clipboard, judged from its current contents where the
    /// facade can read them (desktop). `None` contents, or a record read
    /// back from disk without its digest, give [`Ownership::Unknown`].
    #[must_use]
    pub fn ownership_of(&self, key: &DigestKey, current: Option<&[u8]>) -> Ownership {
        match (&self.digest, current) {
            (Some(digest), Some(current)) => {
                if digest.matches(&key.digest(current)) {
                    Ownership::Owned
                } else {
                    Ownership::NotOwned
                }
            }
            _ => Ownership::Unknown,
        }
    }

    /// Whether the deadline has passed at `now`. A reboot, a moved wall
    /// clock or a missing boot clock counts as passed: the wipe may come
    /// early, never late.
    #[must_use]
    pub fn is_due(&self, now: Moment) -> bool {
        let deadline = self.deadline();
        match (deadline.boot, now.boot) {
            (Some(at), Some(boot)) if deadline.same_boot_as(now) => boot >= at,
            _ => true,
        }
    }

    /// Whether the timed wipe clears the clip at `now`: the deadline has
    /// passed and the clip is not known to belong to someone else.
    #[must_use]
    pub fn should_clear(&self, ownership: Ownership, now: Moment) -> bool {
        self.is_due(now) && Self::should_clear_now(ownership)
    }

    /// Whether a lock or quit clears the clip: unless it is known to belong
    /// to someone else.
    #[must_use]
    pub fn should_clear_now(ownership: Ownership) -> bool {
        ownership != Ownership::NotOwned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::{Clock as _, ManualClock};

    fn key() -> DigestKey {
        DigestKey::from_random_bytes([7; 32])
    }

    #[test]
    fn the_ttl_is_thirty_seconds_and_not_a_setting() {
        assert_eq!(ClipboardPolicy.ttl_secs(), 30);
        let write = ClipboardPolicy.write_for(ClipboardKind::SecretField);
        assert_eq!(
            write,
            ClipboardWrite {
                sensitive: true,
                local_only: true,
                expires_in_secs: Some(30),
            }
        );
    }

    #[test]
    fn tickets_codes_shares_and_generated_secrets_are_sensitive_urls_are_not() {
        for kind in [
            ClipboardKind::SecretField,
            ClipboardKind::PairingTicket,
            ClipboardKind::GeneratedSecret,
            ClipboardKind::TotpCode,
            ClipboardKind::ShamirShare,
        ] {
            let write = ClipboardPolicy.write_for(kind);
            assert!(write.sensitive && write.local_only, "{kind:?}");
        }
        for kind in [
            ClipboardKind::PublicField,
            ClipboardKind::Url,
            ClipboardKind::TrustAnchor,
        ] {
            let write = ClipboardPolicy.write_for(kind);
            assert!(!write.sensitive && !write.local_only, "{kind:?}");
            assert_eq!(write.expires_in_secs, None);
        }
    }

    #[test]
    fn the_wipe_waits_for_the_deadline_and_spares_a_replaced_clip() {
        let clock = ManualClock::new();
        let record = ClipboardRecord::new(&key(), b"hunter2", Some("42".into()), clock.now());
        assert!(!record.should_clear(Ownership::Owned, clock.now()));
        clock.advance(29);
        assert!(!record.should_clear(Ownership::Unknown, clock.now()));
        clock.advance(1);
        assert!(record.should_clear(Ownership::Owned, clock.now()));
        assert!(record.should_clear(Ownership::Unknown, clock.now()));
        assert!(!record.should_clear(Ownership::NotOwned, clock.now()));
    }

    #[test]
    fn a_lock_clears_unless_the_user_replaced_the_clip() {
        assert!(ClipboardRecord::should_clear_now(Ownership::Owned));
        assert!(ClipboardRecord::should_clear_now(Ownership::Unknown));
        assert!(!ClipboardRecord::should_clear_now(Ownership::NotOwned));
    }

    #[test]
    fn ownership_compares_keyed_digests() {
        let key = key();
        let clock = ManualClock::new();
        let record = ClipboardRecord::new(&key, b"hunter2", None, clock.now());
        assert_eq!(
            record.ownership_of(&key, Some(b"hunter2")),
            Ownership::Owned
        );
        assert_eq!(
            record.ownership_of(&key, Some(b"something else")),
            Ownership::NotOwned
        );
        assert_eq!(record.ownership_of(&key, None), Ownership::Unknown);
        // Another process's key never claims the clip.
        let other = DigestKey::from_random_bytes([8; 32]);
        assert_eq!(
            record.ownership_of(&other, Some(b"hunter2")),
            Ownership::NotOwned
        );
    }

    #[test]
    fn the_persisted_record_holds_no_digest_and_reads_back_as_unknown() {
        let key = key();
        let clock = ManualClock::new();
        let record = ClipboardRecord::new(&key, b"1234", Some("token".into()), clock.now());
        let raw = serde_json::to_string(&record).unwrap();
        assert!(!raw.contains("digest"), "{raw}");
        let restored: ClipboardRecord = serde_json::from_str(&raw).unwrap();
        assert_eq!(restored.platform_token(), Some("token"));
        assert_eq!(
            restored.ownership_of(&key, Some(b"1234")),
            Ownership::Unknown
        );
        clock.advance(SENSITIVE_CLIPBOARD_TTL_SECS);
        assert!(restored.should_clear(Ownership::Unknown, clock.now()));
    }

    #[test]
    fn a_reboot_or_moved_wall_clock_makes_the_wipe_due() {
        let clock = ManualClock::new();
        let record = ClipboardRecord::new(&key(), b"x", None, clock.now());
        clock.set_wall(clock.now().wall + 3_600);
        assert!(record.is_due(clock.now()));
        let clock = ManualClock::new();
        let record = ClipboardRecord::new(&key(), b"x", None, clock.now());
        clock.reboot(5, 1);
        assert!(record.is_due(clock.now()));
    }
}
