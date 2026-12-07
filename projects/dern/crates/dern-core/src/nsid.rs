//! Lexicon identifiers used by Dern.
//!
//! Dern uses the `rawkode.academy.dern.*` namespace. Note that atproto reads an
//! NSID's authority in reverse, so these resolve as `dern.academy.rawkode`:
//! records and OAuth `repo:` scopes work, but the schemas cannot be published
//! for DNS-based lexicon resolution.

/// Space type of every Dern vault. Also the OAuth consent boundary.
pub const VAULT_SPACE: &str = "rawkode.academy.dern.vault";
/// Public record holding an account's root and account keys (`rkey = self`).
pub const ROOT: &str = "rawkode.academy.dern.root";
/// Public record certifying one device's keys.
pub const DEVICE: &str = "rawkode.academy.dern.device";
/// Public record revoking a device.
pub const REVOCATION: &str = "rawkode.academy.dern.revocation";
/// Space record: a vault key wrapped to one recipient.
pub const ENVELOPE: &str = "rawkode.academy.dern.envelope";
/// Space record: a vault's membership for one epoch.
pub const META: &str = "rawkode.academy.dern.meta";
/// Space record: one version of an encrypted item.
pub const ITEM: &str = "rawkode.academy.dern.item";
/// Bundle format identifier for machine deliveries.
pub const BUNDLE: &str = "rawkode.academy.dern.bundle";
