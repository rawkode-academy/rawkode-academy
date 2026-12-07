//! Lexicon identifiers used by Kist.
//!
//! Kist uses the `rawkode.academy.kist.*` namespace. Note that atproto reads an
//! NSID's authority in reverse, so these resolve as `kist.academy.rawkode`:
//! records and OAuth `repo:` scopes work, but the schemas cannot be published
//! for DNS-based lexicon resolution.

/// Space type of every Kist vault. Also the OAuth consent boundary.
pub const VAULT_SPACE: &str = "rawkode.academy.kist.vault";
/// Public record holding an account's root and account keys (`rkey = self`).
pub const ROOT: &str = "rawkode.academy.kist.root";
/// Public record certifying one device's keys.
pub const DEVICE: &str = "rawkode.academy.kist.device";
/// Public record revoking a device.
pub const REVOCATION: &str = "rawkode.academy.kist.revocation";
/// Space record: a vault key wrapped to one recipient.
pub const ENVELOPE: &str = "rawkode.academy.kist.envelope";
/// Space record: a vault's membership for one epoch.
pub const META: &str = "rawkode.academy.kist.meta";
/// Space record: one version of an encrypted item.
pub const ITEM: &str = "rawkode.academy.kist.item";
/// Space record: the account's recovery backup, in the personal vault.
pub const RECOVERY: &str = "rawkode.academy.kist.recovery";
/// Bundle format identifier for machine deliveries.
pub const BUNDLE: &str = "rawkode.academy.kist.bundle";
