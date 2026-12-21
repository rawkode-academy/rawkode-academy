//! Lexicon identifiers used by Dern.
//!
//! Dern uses the `academy.rawkode.dern.*` namespace: the authority is
//! `dern.rawkode.academy`, so `_lexicon.dern.rawkode.academy` can point lexicon
//! resolution at the repo that publishes the schemas in `lexicons/`.

/// Space type of every Dern vault. Also the OAuth consent boundary.
pub const VAULT_SPACE: &str = "academy.rawkode.dern.vault";
/// Space type of an account's identity: one member space per account (space
/// key `self`) that holds its root, rotations, devices and revocations, and
/// which other accounts may only read once granted.
pub const IDENTITY_SPACE: &str = "academy.rawkode.dern.identity";
/// Identity record: one head of an account's identity chain (`rkey = h<seq>`).
pub const IDENTITY_HEAD: &str = "academy.rawkode.dern.identityHead";
/// Identity record holding an account's root and account keys (`rkey = self`).
pub const ROOT: &str = "academy.rawkode.dern.root";
/// Identity record certifying a root key and account key rotation.
pub const ROOT_ROTATION: &str = "academy.rawkode.dern.rootRotation";
/// Identity record certifying one device's keys (`rkey = device id`).
pub const DEVICE: &str = "academy.rawkode.dern.device";
/// Identity record revoking a device.
pub const REVOCATION: &str = "academy.rawkode.dern.revocation";
/// Signed set of independently sealed passkey recovery envelopes.
pub const PASSKEY_RECOVERY: &str = "academy.rawkode.dern.passkeyRecovery";
/// Space record: a vault key wrapped to one recipient.
pub const ENVELOPE: &str = "academy.rawkode.dern.envelope";
/// Space record: a vault's membership for one epoch.
pub const META: &str = "academy.rawkode.dern.meta";
/// Space record: one version of an encrypted item.
pub const ITEM: &str = "academy.rawkode.dern.item";
/// Space type of a pairing session: a private mailbox, keyed by the
/// session id, that two of an account's devices use to pair.
pub const PAIRING_SPACE: &str = "academy.rawkode.dern.pairing";
/// Space record: one pairing message.
pub const PAIRING_MESSAGE: &str = "academy.rawkode.dern.pairingMessage";
/// Space type of an introduction: a short-lived mailbox on the host
/// account's PDS, keyed by [`crate::introduction::session_id`], where two
/// accounts exchange the nonces behind a short matching code.
pub const INTRODUCTION_SPACE: &str = "academy.rawkode.dern.introduction";
/// Space record: one introduction message.
pub const INTRODUCTION_MESSAGE: &str = "academy.rawkode.dern.introductionMessage";
/// Bundle format identifier for machine deliveries.
pub const BUNDLE: &str = "academy.rawkode.dern.bundle";
/// Signed revocation list snapshot for offline machine bundle verification.
pub const CRL: &str = "academy.rawkode.dern.crl";
/// Space record: encrypted chunked file attachment metadata & `ATProto` blob reference.
pub const BLOB: &str = "academy.rawkode.dern.blob";
/// Encrypted personal account index record stored in the Personal vault.
pub const INDEX: &str = "academy.rawkode.dern.index";
/// Space record: encrypted vault invitation for in-app discovery.
pub const INVITE: &str = "academy.rawkode.dern.invite";
/// Space record: hash-chained, ML-DSA-65 signed append-only team audit log entry.
pub const AUDIT_LOG: &str = "academy.rawkode.dern.audit";
/// Space record: X-Wing + XChaCha20-Poly1305 wrapped Shamir recovery share.
pub const RECOVERY_SHARE: &str = "academy.rawkode.dern.recoveryShare";
