//! Machine bundles: an environment's secrets sealed to one machine's key, for
//! push-based delivery through git, an OCI registry or a file copy.
//!
//! A machine has no atproto account. It holds an ML-DSA-65 + X-Wing key pair
//! and is configured with a [`TrustAnchor`]: the DID and root key fingerprint
//! of the account whose devices may issue bundles to it. A bundle carries the
//! issuer's root record and device certificate, so it verifies offline.
//!
//! Offline verification cannot see revocations on its own. Only a
//! [`SignedCrl`] stops a revoked device: a short bundle lifetime (an hour by
//! default) limits how long an old bundle can be replayed, but a revoked
//! device can still sign new ones. A machine remembers, in a [`ReplayGuard`],
//! the vault it is bound to, the newest bundle `(epoch, issued_at, digest)`
//! it applied and the devices that issued it, and the newest CRL it applied
//! with every device a CRL has revoked. An old bundle, a same-second swap, one
//! from another vault, one that moves the epoch further ahead than the
//! machine's epoch allowance permits, or an older CRL is refused, and
//! revocations stay in force once seen. The allowance is cumulative: at most
//! [`MAX_EPOCH_ADVANCE`] epochs at once, recovering one per
//! [`EPOCH_ADVANCE_PERIOD`]. The epoch is the issuer's word, so the floor it
//! sets lapses once the bundle that set it can no longer be live: a bundle
//! issued more than [`MAX_TTL`] after the newest one applied is not held to
//! it. An inflated epoch, from the first bundle a machine applies or from any
//! other, therefore locks out legitimate bundles for at most [`MAX_TTL`], and
//! a CRL that revokes its issuer clears it at once. Only the account root key
//! signs CRLs, so neither a revoked device nor a stolen one can vouch that it
//! is not revoked, or revoke others.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::{KemPublicKey, Sealed, Signer, VerifyingKey};
use crate::encoding::{Bytes, Transcript, b64, hex, sha256, unb64};
use crate::keys::{DeviceId, DeviceKeys, DeviceKind, LocalIdentity};
use crate::records::{DeviceRecord, RootRecord};
use crate::{Error, Result, cert, env_policy, nsid};

const MACHINE_PREFIX: &str = "dern-machine:";

/// Default bundle lifetime: one hour.
pub const DEFAULT_TTL: u64 = 3600;

/// Longest lifetime a bundle may have: one week.
pub const MAX_TTL: u64 = 7 * 24 * 3600;

/// How far in the future a bundle's issue time may be, for clock skew.
pub const MAX_SKEW: u64 = 300;

/// How many vault epochs a machine's replay guard may move forward at once.
///
/// The bundle epoch is the issuer's word, not a signed vault record, so the
/// advance is rationed: the guard holds an allowance of this many epochs,
/// every applied bundle spends the epochs it advances, and one epoch comes
/// back per [`EPOCH_ADVANCE_PERIOD`]. A chain of bundles therefore cannot move
/// the guard further than one large bundle could. A burst of more rotations
/// than this between two bundles is refused until the allowance recovers, or
/// until the newest applied bundle is [`MAX_TTL`] old and its epoch floor
/// lapses; resetting the machine's state also clears it.
pub const MAX_EPOCH_ADVANCE: u64 = 8;

/// Seconds for one epoch of spent allowance to come back.
pub const EPOCH_ADVANCE_PERIOD: u64 = 24 * 3600;

/// A machine's public keys, shareable as a single string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachinePublic {
    /// ML-DSA-65 key.
    pub sign: VerifyingKey,
    /// X-Wing key.
    pub kem: KemPublicKey,
}

#[derive(Serialize, Deserialize)]
struct MachinePublicWire {
    sign: Bytes,
    kem: Bytes,
}

impl MachinePublic {
    /// The public half of a machine's keys.
    #[must_use]
    pub fn of(keys: &DeviceKeys) -> Self {
        let p = keys.public();
        Self {
            sign: p.sign,
            kem: p.kem,
        }
    }

    /// The machine's identifier.
    #[must_use]
    pub fn id(&self) -> DeviceId {
        DeviceId::of(&self.sign, &self.kem)
    }

    /// Encodes as `dern-machine:<base64url json>`.
    #[must_use]
    pub fn encode(&self) -> String {
        let wire = MachinePublicWire {
            sign: self.sign.to_bytes(),
            kem: self.kem.to_bytes(),
        };
        format!(
            "{MACHINE_PREFIX}{}",
            b64(&serde_json::to_vec(&wire).expect("serializes"))
        )
    }

    /// Parses [`MachinePublic::encode`] output.
    pub fn decode(s: &str) -> Result<Self> {
        let body = s.trim().strip_prefix(MACHINE_PREFIX).ok_or_else(|| {
            Error::malformed("machine key", format!("must start with {MACHINE_PREFIX}"))
        })?;
        let wire: MachinePublicWire = serde_json::from_slice(&unb64(body)?)
            .map_err(|e| Error::malformed("machine key", e))?;
        Ok(Self {
            sign: VerifyingKey::from_bytes(&wire.sign)?,
            kem: KemPublicKey::from_bytes(&wire.kem)?,
        })
    }
}

/// Which account a machine accepts bundles from: `<did>#<fingerprint>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustAnchor {
    /// Issuing account.
    pub did: String,
    /// SHA-256 of its root key, hex.
    pub fingerprint: String,
}

impl TrustAnchor {
    /// The anchor for an account's root key.
    #[must_use]
    pub fn for_root(did: &str, root_key: &[u8]) -> Self {
        Self {
            did: did.into(),
            fingerprint: hex(&sha256(root_key)),
        }
    }

    /// Parses `<did>#<fingerprint>`.
    pub fn parse(s: &str) -> Result<Self> {
        let (did, fp) = s
            .trim()
            .split_once('#')
            .ok_or_else(|| Error::malformed("trust anchor", "expected <did>#<fingerprint>"))?;
        let fingerprint = fp.to_ascii_lowercase();
        if !did.starts_with("did:")
            || did.chars().any(|c| c.is_whitespace() || c.is_control())
            || fingerprint.len() != 64
            || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(Error::malformed(
                "trust anchor",
                "expected <did>#<64 hex digit fingerprint>",
            ));
        }
        Ok(Self {
            did: did.into(),
            fingerprint,
        })
    }
}

impl std::fmt::Display for TrustAnchor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}#{}", self.did, self.fingerprint)
    }
}

/// A sealed environment for one machine.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bundle {
    /// Format identifier.
    #[serde(rename = "$type")]
    pub ty: String,
    /// Source vault.
    pub vault: String,
    /// Vault epoch the secrets were read at.
    pub epoch: u64,
    /// Unix seconds.
    pub issued_at: u64,
    /// Unix seconds after which the machine must refuse the bundle.
    pub expires_at: u64,
    /// Recipient machine.
    pub recipient: DeviceId,
    /// Issuing account.
    pub issuer_did: String,
    /// Issuer's root record.
    pub issuer_root: RootRecord,
    /// Issuing device's certificate.
    pub issuer_device: DeviceRecord,
    /// The certificates above the issuing device's, when a device vouched
    /// for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issuer_chain: Vec<DeviceRecord>,
    /// X-Wing ciphertext.
    pub enc: Bytes,
    /// Sealed environment.
    pub ct: Bytes,
    /// Issuing device's signature.
    pub sig: Bytes,
}

impl Bundle {
    fn context(&self) -> Vec<u8> {
        let mut t = Transcript::new("dern/v1/bundle-context");
        t.append_str("vault", &self.vault)
            .append_u64("epoch", self.epoch)
            .append_u64("issuedAt", self.issued_at)
            .append_u64("expiresAt", self.expires_at)
            .append_str("recipient", &self.recipient.0)
            .append_str("issuer", &self.issuer_did)
            .append_str("issuerDevice", &self.issuer_device.device_id.0);
        t.as_bytes().to_vec()
    }

    fn transcript(&self) -> Transcript {
        let mut t = Transcript::new("dern/v1/bundle");
        t.append("context", &self.context())
            .append("enc", self.enc.as_slice())
            .append("ct", self.ct.as_slice());
        t
    }

    /// SHA-256 digest of the signed bundle transcript and signature.
    #[must_use]
    pub fn digest(&self) -> [u8; 32] {
        let mut t = self.transcript();
        t.append("sig", self.sig.as_slice());
        t.digest()
    }
}

/// Inputs for sealing a bundle.
#[derive(Debug)]
pub struct SealBundle<'a> {
    /// Source vault.
    pub vault: &'a str,
    /// Vault epoch.
    pub epoch: u64,
    /// Variables to deliver.
    pub env: &'a BTreeMap<String, String>,
    /// Issuing device.
    pub issuer: &'a LocalIdentity,
    /// Issuer's root record.
    pub issuer_root: &'a RootRecord,
    /// Issuing device's certificate.
    pub issuer_device: &'a DeviceRecord,
    /// The certificates above it.
    pub issuer_chain: &'a [DeviceRecord],
    /// Recipient machine.
    pub recipient: &'a MachinePublic,
    /// Unix seconds.
    pub now: u64,
    /// Lifetime in seconds.
    pub ttl: u64,
}

/// Seals and signs a bundle. Only full devices issue bundles.
pub fn seal(args: &SealBundle<'_>) -> Result<Bundle> {
    if args.issuer.kind != DeviceKind::Full {
        return Err(Error::NotAuthorized(
            "only full devices issue bundles".into(),
        ));
    }
    if args.epoch == 0 {
        return Err(Error::Protocol("bundle epoch must be at least 1".into()));
    }
    if args.ttl == 0 || args.ttl > MAX_TTL {
        return Err(Error::Protocol(format!(
            "bundle lifetime must be 1..={MAX_TTL} seconds"
        )));
    }
    env_policy::validate_env(args.env)?;
    let expires_at = args
        .now
        .checked_add(args.ttl)
        .ok_or_else(|| Error::Protocol("bundle expiry overflows".into()))?;
    let mut b = Bundle {
        ty: nsid::BUNDLE.into(),
        vault: args.vault.into(),
        epoch: args.epoch,
        issued_at: args.now,
        expires_at,
        recipient: args.recipient.id(),
        issuer_did: args.issuer.did.clone(),
        issuer_root: args.issuer_root.clone(),
        issuer_device: args.issuer_device.clone(),
        issuer_chain: args.issuer_chain.to_vec(),
        enc: Bytes::default(),
        ct: Bytes::default(),
        sig: Bytes::default(),
    };
    let ctx = b.context();
    let plain =
        Zeroizing::new(serde_json::to_vec(args.env).map_err(|e| Error::malformed("env", e))?);
    let sealed = args.recipient.kem.seal(&ctx, &ctx, &plain)?;
    b.enc = sealed.enc;
    b.ct = sealed.ct;
    b.sig = args.issuer.device.signer().sign(b.transcript().as_bytes());
    Ok(b)
}

/// What a machine remembers between bundles.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayGuard {
    /// The vault this machine takes bundles from, fixed by the first one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<String>,
    /// Highest vault epoch applied so far.
    #[serde(default)]
    pub epoch: u64,
    /// Issue time of the newest bundle applied.
    #[serde(default)]
    pub issued_at: u64,
    /// Digest of the newest bundle applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<[u8; 32]>,
    /// The devices that issued the newest bundle applied: the issuing device
    /// and the devices above it. When a CRL revokes one of them, the epoch and
    /// digest it set are cleared, so a revoked device cannot lock the machine
    /// out with an inflated epoch.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub issuers: BTreeSet<DeviceId>,
    /// Issue time of the newest CRL applied. An older CRL is refused.
    #[serde(default)]
    pub crl_issued_at: u64,
    /// Every device revoked by a CRL this machine has applied. A later CRL
    /// cannot lift these revocations.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub revoked: BTreeSet<DeviceId>,
    /// Epochs of the [`MAX_EPOCH_ADVANCE`] allowance spent and not yet
    /// recovered. Zero means the whole allowance is available.
    #[serde(default)]
    pub epoch_advance_spent: u64,
    /// The machine time from which spent allowance recovers, one epoch per
    /// [`EPOCH_ADVANCE_PERIOD`].
    #[serde(default)]
    pub epoch_advance_counted_at: u64,
}

/// The epoch allowance a guard holds at `now`: epochs spent and the time
/// they recover from. Whole periods since the guard last counted are given
/// back, and the part of a period not yet over is kept.
fn recovered_epoch_advance(guard: &ReplayGuard, now: u64) -> (u64, u64) {
    let periods = now.saturating_sub(guard.epoch_advance_counted_at) / EPOCH_ADVANCE_PERIOD;
    let spent = guard
        .epoch_advance_spent
        .min(MAX_EPOCH_ADVANCE)
        .saturating_sub(periods);
    if spent == 0 {
        (0, now.max(guard.epoch_advance_counted_at))
    } else {
        (
            spent,
            guard.epoch_advance_counted_at + periods * EPOCH_ADVANCE_PERIOD,
        )
    }
}

/// Checks `bundle` against what the machine already applied and returns the
/// epoch allowance to store with it: epochs spent and the time they recover
/// from.
fn check_replay_guard(
    bundle: &Bundle,
    guard: &ReplayGuard,
    digest: [u8; 32],
    now: u64,
) -> Result<(u64, u64)> {
    if let Some(expected_vault) = &guard.vault
        && *expected_vault != bundle.vault
    {
        return Err(Error::NotAuthorized(format!(
            "this machine takes bundles from {expected_vault}, not {}",
            bundle.vault
        )));
    }
    let (spent, counted_at) = recovered_epoch_advance(guard, now);
    // The epoch floor binds only while the bundle that set it could still be
    // live. A bundle issued more than MAX_TTL after it is newer than anything
    // that floor protects, and its issue time is capped at the machine's clock
    // plus the allowed skew, so an inflated epoch cannot lock legitimate
    // bundles out for longer.
    let floor_is_live =
        guard.epoch > 0 && bundle.issued_at <= guard.issued_at.saturating_add(MAX_TTL);
    if !floor_is_live {
        if guard.digest.is_none() && bundle.issued_at < guard.issued_at {
            return Err(Error::Rollback(
                "bundle is older than one already applied".into(),
            ));
        }
        return Ok((spent, counted_at));
    }
    if bundle.epoch < guard.epoch {
        return Err(Error::Rollback(
            "bundle epoch is older than one already applied".into(),
        ));
    }
    // The advance is rationed across bundles, so a chain of small steps cannot
    // move the floor further than one large step.
    let advance = bundle.epoch - guard.epoch;
    let available = MAX_EPOCH_ADVANCE - spent;
    if advance > available {
        return Err(Error::Protocol(format!(
            "bundle epoch {} is too far ahead of epoch {} already applied \
             (at most {} more epochs for now)",
            bundle.epoch, guard.epoch, available
        )));
    }
    if bundle.epoch == guard.epoch {
        if bundle.issued_at < guard.issued_at {
            return Err(Error::Rollback(
                "bundle is older than one already applied".into(),
            ));
        }
        if bundle.issued_at == guard.issued_at && guard.digest != Some(digest) {
            return Err(Error::Rollback(
                "different bundle with same epoch and timestamp already applied".into(),
            ));
        }
    }
    Ok((spent + advance, counted_at))
}

/// A short-lived signed list of revoked device IDs for offline machine bundle
/// verification (`academy.rawkode.dern.crl`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedCrl {
    /// Lexicon type (`academy.rawkode.dern.crl`).
    #[serde(rename = "$type")]
    pub ty: String,
    /// Issuing account DID.
    pub issuer_did: String,
    /// Issuer's root record.
    pub issuer_root: RootRecord,
    /// Issuing full device's certificate. Always absent: only the account
    /// root key signs CRLs, and [`verify_crl`] refuses one that carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer_device: Option<DeviceRecord>,
    /// Certificates above `issuer_device`. Always empty, like `issuer_device`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issuer_chain: Vec<DeviceRecord>,
    /// Revoked device IDs included in this snapshot (sorted, unique).
    pub revoked: BTreeSet<DeviceId>,
    /// Unix seconds when issued.
    pub issued_at: u64,
    /// Unix seconds after which machines must refuse this CRL.
    pub expires_at: u64,
    /// ML-DSA-65 signature by the root key or `issuer_device`.
    pub sig: Bytes,
}

impl SignedCrl {
    /// Transcript signed by the root key or issuing full device.
    #[must_use]
    pub fn transcript(&self) -> Transcript {
        let mut t = Transcript::new(if self.issuer_device.is_some() {
            "dern/v2/crl-device"
        } else {
            "dern/v2/crl-root"
        });
        t.append_str("issuerDid", &self.issuer_did)
            .append("issuerRootKey", self.issuer_root.root_key.as_slice())
            .append_opt(
                "issuerDevice",
                self.issuer_device
                    .as_ref()
                    .map(|d| d.device_id.0.as_bytes()),
            )
            .append_u64("issuedAt", self.issued_at)
            .append_u64("expiresAt", self.expires_at)
            .append_u64("revokedCount", self.revoked.len() as u64);
        for id in &self.revoked {
            t.append_str("revoked", &id.0);
        }
        t
    }
}

/// Inputs for issuing a [`SignedCrl`].
pub struct IssueCrl<'a> {
    /// Account DID.
    pub issuer_did: &'a str,
    /// Account root record.
    pub issuer_root: &'a RootRecord,
    /// Revoked device IDs to include in the snapshot.
    pub revoked: &'a BTreeSet<DeviceId>,
    /// The account's root key. Only the root signs CRLs: a device-signed
    /// CRL could come from the very device it should revoke.
    pub root: &'a dyn Signer,
    /// Unix seconds.
    pub now: u64,
    /// Lifetime in seconds (`1..=MAX_TTL`).
    pub ttl: u64,
}

impl std::fmt::Debug for IssueCrl<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssueCrl")
            .field("issuer_did", &self.issuer_did)
            .field("revoked", &self.revoked)
            .field("root", &self.root.verifying_key())
            .field("now", &self.now)
            .field("ttl", &self.ttl)
            .finish_non_exhaustive()
    }
}

/// Issues and signs a short-lived [`SignedCrl`] snapshot.
pub fn issue_crl(args: &IssueCrl<'_>) -> Result<SignedCrl> {
    if args.ttl == 0 || args.ttl > MAX_TTL {
        return Err(Error::Protocol(format!(
            "crl lifetime must be 1..={MAX_TTL} seconds"
        )));
    }
    let expires_at = args
        .now
        .checked_add(args.ttl)
        .ok_or_else(|| Error::Protocol("crl expiry overflows".into()))?;

    if args.root.verifying_key().as_slice() != args.issuer_root.root_key.as_slice() {
        return Err(Error::NotAuthorized(
            "root signer does not match issuer_root".into(),
        ));
    }

    let mut crl = SignedCrl {
        ty: nsid::CRL.into(),
        issuer_did: args.issuer_did.into(),
        issuer_root: args.issuer_root.clone(),
        issuer_device: None,
        issuer_chain: Vec::new(),
        revoked: args.revoked.clone(),
        issued_at: args.now,
        expires_at,
        sig: Bytes::default(),
    };
    crl.sig = args.root.sign(crl.transcript().as_bytes());
    Ok(crl)
}

/// Verifies a [`SignedCrl`] against `anchor` and `now`.
pub fn verify_crl(crl: &SignedCrl, anchor: &TrustAnchor, now: u64) -> Result<()> {
    if crl.ty != nsid::CRL {
        return Err(Error::Malformed {
            what: "crl",
            detail: format!("unexpected $type {:?}, expected {:?}", crl.ty, nsid::CRL),
        });
    }
    if crl.issuer_did != anchor.did {
        return Err(Error::NotAuthorized(format!(
            "crl issued by {}, expected {}",
            crl.issuer_did, anchor.did
        )));
    }
    if TrustAnchor::for_root(&anchor.did, crl.issuer_root.root_key.as_slice()) != *anchor {
        return Err(Error::RootKeyChanged {
            did: anchor.did.clone(),
        });
    }
    let root = VerifyingKey::from_bytes(&crl.issuer_root.root_key)?;
    root.verify(
        "root record",
        crl.issuer_root.transcript(&anchor.did).as_bytes(),
        &crl.issuer_root.sig,
    )?;
    if crl.expires_at <= crl.issued_at
        || crl.issued_at > now.saturating_add(MAX_SKEW)
        || crl.expires_at - crl.issued_at > MAX_TTL
    {
        return Err(Error::NotAuthorized("crl times are implausible".into()));
    }
    if now > crl.expires_at {
        return Err(Error::NotAuthorized("crl has expired".into()));
    }
    // A device-signed CRL is refused: the device it should revoke could sign
    // a fresh, empty one, and a device not yet known to be revoked could
    // revoke every other device. Only the root key speaks for the account.
    if crl.issuer_device.is_some() || !crl.issuer_chain.is_empty() {
        return Err(Error::NotAuthorized(
            "crl is signed by a device; only the account root key may sign one".into(),
        ));
    }
    root.verify("crl", crl.transcript().as_bytes(), &crl.sig)?;
    Ok(())
}

/// Verifies `crl` against `anchor` and `now`, checks it against what the
/// machine already applied, and returns `guard` with the CRL merged in.
///
/// Only root-signed CRLs verify, so every revocation comes from the account
/// root. An older CRL than the newest applied is refused. Revocations
/// accumulate, as revocations in the account itself are permanent, so a CRL
/// built from a PDS that withheld a revocation does not lift it. When the CRL
/// revokes a device that issued the newest bundle applied, the epoch and
/// digest that bundle set are cleared; its issue time is kept, so older
/// bundles stay refused. The issue time recorded is capped at `now`, so a
/// CRL dated ahead within the allowed clock skew does not make the next
/// legitimate one look older.
///
/// A machine should persist the result even if the bundle it is about to open
/// is then refused, so the revocations are not lost.
pub fn apply_crl(
    crl: &SignedCrl,
    anchor: &TrustAnchor,
    guard: &ReplayGuard,
    now: u64,
) -> Result<ReplayGuard> {
    verify_crl(crl, anchor, now)?;
    if crl.issued_at < guard.crl_issued_at {
        return Err(Error::Rollback(
            "crl is older than one already applied".into(),
        ));
    }
    let mut next = guard.clone();
    next.crl_issued_at = crl.issued_at.min(now).max(guard.crl_issued_at);
    next.revoked.extend(crl.revoked.iter().cloned());
    if next.issuers.iter().any(|id| next.revoked.contains(id)) {
        next.epoch = 0;
        next.digest = None;
        next.issuers.clear();
    }
    Ok(next)
}

fn check_revocations_and_allowlist(
    bundle: &Bundle,
    revoked: &BTreeSet<DeviceId>,
    allowed_issuers: Option<&BTreeSet<DeviceId>>,
) -> Result<()> {
    if revoked.contains(&bundle.issuer_device.device_id)
        || bundle
            .issuer_chain
            .iter()
            .any(|c| revoked.contains(&c.device_id))
    {
        return Err(Error::NotAuthorized(format!(
            "bundle issuer device {} is revoked by crl",
            bundle.issuer_device.device_id
        )));
    }
    if revoked.contains(&bundle.recipient) {
        return Err(Error::NotAuthorized(format!(
            "recipient machine {} is revoked by crl",
            bundle.recipient
        )));
    }
    if let Some(allowed) = allowed_issuers
        && !allowed.contains(&bundle.issuer_device.device_id)
    {
        return Err(Error::NotAuthorized(format!(
            "bundle issuer device {} is not in allowed issuers",
            bundle.issuer_device.device_id
        )));
    }
    Ok(())
}

/// Verifies a bundle against the machine's trust anchor, optional [`SignedCrl`]
/// (applied to the guard with [`apply_crl`]), the revocations the guard
/// remembers, optional `allowed_issuers` device allowlist, and replay guard,
/// and opens it. Returns the environment and the updated [`ReplayGuard`] to
/// persist.
pub fn open_with_crl(
    bundle: &Bundle,
    machine: &DeviceKeys,
    anchor: &TrustAnchor,
    guard: &ReplayGuard,
    crl: Option<&SignedCrl>,
    allowed_issuers: Option<&BTreeSet<DeviceId>>,
    now: u64,
) -> Result<(BTreeMap<String, String>, ReplayGuard)> {
    let guard = match crl {
        Some(crl) => apply_crl(crl, anchor, guard, now)?,
        None => guard.clone(),
    };
    if bundle.ty != nsid::BUNDLE {
        return Err(Error::Malformed {
            what: "bundle",
            detail: format!(
                "unexpected $type {:?}, expected {:?}",
                bundle.ty,
                nsid::BUNDLE
            ),
        });
    }
    if bundle.epoch == 0 {
        return Err(Error::Protocol("bundle epoch must be at least 1".into()));
    }
    if bundle.issuer_did != anchor.did {
        return Err(Error::NotAuthorized(format!(
            "bundle issued by {}, expected {}",
            bundle.issuer_did, anchor.did
        )));
    }
    if TrustAnchor::for_root(&anchor.did, bundle.issuer_root.root_key.as_slice()) != *anchor {
        return Err(Error::RootKeyChanged {
            did: anchor.did.clone(),
        });
    }
    // Checks the root record, then the chain from it down to the issuer.
    let device = cert::verify_chain(
        &anchor.did,
        &bundle.issuer_root,
        &bundle.issuer_chain,
        &bundle.issuer_device,
    )?;
    if device.kind != DeviceKind::Full {
        return Err(Error::NotAuthorized("bundle issued by a machine".into()));
    }
    check_revocations_and_allowlist(bundle, &guard.revoked, allowed_issuers)?;
    device
        .public
        .sign
        .verify("bundle", bundle.transcript().as_bytes(), &bundle.sig)?;
    if bundle.recipient != machine.id() {
        return Err(Error::NotAuthorized(
            "bundle is for a different machine".into(),
        ));
    }
    if bundle.expires_at <= bundle.issued_at
        || bundle.issued_at > now.saturating_add(MAX_SKEW)
        || bundle.expires_at - bundle.issued_at > MAX_TTL
    {
        return Err(Error::NotAuthorized("bundle times are implausible".into()));
    }
    if now > bundle.expires_at {
        return Err(Error::NotAuthorized("bundle has expired".into()));
    }
    let digest = bundle.digest();
    let (epoch_advance_spent, epoch_advance_counted_at) =
        check_replay_guard(bundle, &guard, digest, now)?;
    let ctx = bundle.context();
    let plain = machine.open(
        "bundle",
        &ctx,
        &ctx,
        &Sealed {
            enc: bundle.enc.clone(),
            ct: bundle.ct.clone(),
        },
    )?;
    let env: BTreeMap<String, String> =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("bundle env", e))?;
    env_policy::validate_env(&env)?;
    Ok((
        env,
        ReplayGuard {
            vault: Some(bundle.vault.clone()),
            epoch: bundle.epoch,
            issued_at: bundle.issued_at,
            digest: Some(digest),
            issuers: std::iter::once(&bundle.issuer_device)
                .chain(&bundle.issuer_chain)
                .map(|c| c.device_id.clone())
                .collect(),
            crl_issued_at: guard.crl_issued_at,
            revoked: guard.revoked,
            epoch_advance_spent,
            epoch_advance_counted_at,
        },
    ))
}

/// Verifies a bundle against the machine's trust anchor and replay guard and
/// opens it. Returns the environment and the guard to store if the
/// environment is applied.
pub fn open(
    bundle: &Bundle,
    machine: &DeviceKeys,
    anchor: &TrustAnchor,
    guard: &ReplayGuard,
    now: u64,
) -> Result<(BTreeMap<String, String>, ReplayGuard)> {
    open_with_crl(bundle, machine, anchor, guard, None, None, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{AccountKeys, DeviceKind};

    fn test_issuer() -> (
        AccountKeys,
        RootRecord,
        DeviceRecord,
        LocalIdentity,
        TrustAnchor,
    ) {
        let account = AccountKeys::generate();
        let device = DeviceKeys::generate();
        let issuer = LocalIdentity {
            did: "did:plc:alice".into(),
            device: device.clone(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: Some(account.clone()),
        };
        let root = cert::sign_root("did:plc:alice", &account, 1);
        let cert = cert::certify_device(
            "did:plc:alice",
            account.root(),
            &device.public(),
            "laptop",
            DeviceKind::Full,
            1,
        )
        .unwrap();
        let anchor = TrustAnchor::parse(
            &TrustAnchor::for_root("did:plc:alice", root.root_key.as_slice()).to_string(),
        )
        .unwrap();
        (account, root, cert, issuer, anchor)
    }

    #[test]
    fn bundles_open_only_for_their_machine_and_anchor() {
        let (_account, root, cert, issuer, anchor) = test_issuer();
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::decode(&MachinePublic::of(&machine).encode()).unwrap();
        let env = BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://x".to_owned())]);
        let vault = "at:space/did:plc:alice/academy.rawkode.dern.vault/prod";
        let b = seal(&SealBundle {
            vault,
            epoch: 1,
            env: &env,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 100,
            ttl: 60,
        })
        .unwrap();
        let fresh = ReplayGuard::default();
        let (opened, guard) = open(&b, &machine, &anchor, &fresh, 120).unwrap();
        assert_eq!(opened, env);
        assert_eq!(guard.epoch, 1);
        assert_eq!(guard.digest, Some(b.digest()));
        assert!(open(&b, &machine, &anchor, &fresh, 161).is_err(), "expired");
        assert!(
            open(&b, &DeviceKeys::generate(), &anchor, &fresh, 120).is_err(),
            "other machine"
        );
        let other = TrustAnchor::for_root(
            "did:plc:alice",
            AccountKeys::generate().root().verifying_key().as_slice(),
        );
        assert!(
            open(&b, &machine, &other, &fresh, 120).is_err(),
            "other anchor"
        );

        // Replays of older bundles and bundles from other vaults are refused.
        let newer = ReplayGuard {
            issued_at: 101,
            ..guard.clone()
        };
        assert!(open(&b, &machine, &anchor, &newer, 120).is_err(), "older");
        let elsewhere = ReplayGuard {
            vault: Some("at:space/did:plc:alice/academy.rawkode.dern.vault/dev".into()),
            ..ReplayGuard::default()
        };
        assert!(
            open(&b, &machine, &anchor, &elsewhere, 120).is_err(),
            "other vault"
        );
        assert!(
            open(&b, &machine, &anchor, &guard, 120).is_ok(),
            "same bundle again is idempotent"
        );
    }

    #[test]
    fn replay_guard_enforces_epoch_digest_and_metadata() {
        let (_account, root, cert, issuer, anchor) = test_issuer();
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::of(&machine);
        let env = BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://x".to_owned())]);
        let vault = "at:space/did:plc:alice/academy.rawkode.dern.vault/prod";
        let b = seal(&SealBundle {
            vault,
            epoch: 1,
            env: &env,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 100,
            ttl: 60,
        })
        .unwrap();
        let fresh = ReplayGuard::default();
        let (_, guard) = open(&b, &machine, &anchor, &fresh, 120).unwrap();

        // Epoch rollback is refused even with a newer issued_at.
        let higher_epoch = ReplayGuard {
            epoch: 2,
            issued_at: 90,
            ..guard.clone()
        };
        assert!(matches!(
            open(&b, &machine, &anchor, &higher_epoch, 120),
            Err(Error::Rollback(_))
        ));

        // Same-second different-digest bundle is refused.
        let env2 = BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://other".to_owned())]);
        let b2 = seal(&SealBundle {
            vault,
            epoch: 1,
            env: &env2,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 100,
            ttl: 60,
        })
        .unwrap();
        assert!(matches!(
            open(&b2, &machine, &anchor, &guard, 120),
            Err(Error::Rollback(_))
        ));

        // Future-skewed bundle in epoch 1 does not DoS a rotation to epoch 2.
        let skewed = seal(&SealBundle {
            vault,
            epoch: 1,
            env: &env,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 350,
            ttl: 60,
        })
        .unwrap();
        let (_, skewed_guard) = open(&skewed, &machine, &anchor, &fresh, 100).unwrap();
        let rotated = seal(&SealBundle {
            vault,
            epoch: 2,
            env: &env2,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 120,
            ttl: 60,
        })
        .unwrap();
        assert!(open(&rotated, &machine, &anchor, &skewed_guard, 120).is_ok());

        // Wrong $type and expires_at <= issued_at are refused.
        let mut bad_ty = b.clone();
        bad_ty.ty = "academy.rawkode.dern.other".into();
        assert!(open(&bad_ty, &machine, &anchor, &fresh, 120).is_err());

        let mut bad_times = b;
        bad_times.expires_at = bad_times.issued_at;
        bad_times.sig = issuer
            .device
            .signer()
            .sign(bad_times.transcript().as_bytes());
        assert!(open(&bad_times, &machine, &anchor, &fresh, 100).is_err());
    }

    #[test]
    fn rejects_short_anchor_and_machine_issuer() {
        let (_account, root, cert, mut issuer, _anchor) = test_issuer();
        issuer.kind = DeviceKind::Machine;
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::of(&machine);
        let env = BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://x".to_owned())]);
        let vault = "at:space/did:plc:alice/academy.rawkode.dern.vault/prod";
        assert!(
            seal(&SealBundle {
                vault,
                epoch: 1,
                env: &env,
                issuer: &issuer,
                issuer_root: &root,
                issuer_device: &cert,
                issuer_chain: &[],
                recipient: &recipient,
                now: 100,
                ttl: 60,
            })
            .is_err()
        );
        assert!(
            TrustAnchor::parse("did:plc:alice#abcd").is_err(),
            "short fingerprint"
        );
    }

    #[test]
    fn rejects_forbidden_env_vars_in_bundle() {
        let (_account, root, cert, issuer, anchor) = test_issuer();
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::of(&machine);
        let vault = "at:space/did:plc:alice/academy.rawkode.dern.vault/prod";
        let evil_env = BTreeMap::from([("OPENSSL_CONF".to_owned(), "/tmp/evil.cnf".to_owned())]);

        assert!(
            seal(&SealBundle {
                vault,
                epoch: 1,
                env: &evil_env,
                issuer: &issuer,
                issuer_root: &root,
                issuer_device: &cert,
                issuer_chain: &[],
                recipient: &recipient,
                now: 100,
                ttl: 60,
            })
            .is_err()
        );

        // Even if a malicious full device bypasses `bundle::seal` and builds a
        // valid signed bundle containing a forbidden env var, `bundle::open` refuses it.
        let mut forged = Bundle {
            ty: nsid::BUNDLE.into(),
            vault: vault.into(),
            epoch: 1,
            issued_at: 100,
            expires_at: 160,
            recipient: recipient.id(),
            issuer_did: issuer.did.clone(),
            issuer_root: root,
            issuer_device: cert,
            issuer_chain: vec![],
            enc: Bytes::default(),
            ct: Bytes::default(),
            sig: Bytes::default(),
        };
        let ctx = forged.context();
        let sealed = recipient
            .kem
            .seal(&ctx, &ctx, &serde_json::to_vec(&evil_env).unwrap())
            .unwrap();
        forged.enc = sealed.enc;
        forged.ct = sealed.ct;
        forged.sig = issuer.device.signer().sign(forged.transcript().as_bytes());
        assert!(open(&forged, &machine, &anchor, &ReplayGuard::default(), 120).is_err());
    }

    struct VouchedFixture {
        account: AccountKeys,
        root: RootRecord,
        cert: DeviceRecord,
        issuer: LocalIdentity,
        child: LocalIdentity,
        anchor: TrustAnchor,
        machine: DeviceKeys,
        bundle_from_parent: Bundle,
        bundle_from_child: Bundle,
    }

    fn vouched_fixture() -> VouchedFixture {
        let (account, root, cert, issuer, anchor) = test_issuer();
        let child_keys = DeviceKeys::generate();
        let child_cert = cert::vouch_for_device(
            "did:plc:alice",
            &account.root().verifying_key(),
            &issuer.device,
            &child_keys.public(),
            "desktop",
            DeviceKind::Full,
            2,
        )
        .unwrap();
        let child = LocalIdentity {
            did: "did:plc:alice".into(),
            device: child_keys,
            kind: DeviceKind::Full,
            name: "desktop".into(),
            account: None,
        };
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::of(&machine);
        let env = BTreeMap::from([("API_KEY".to_owned(), "secret".to_owned())]);
        let vault = "at:space/did:plc:alice/academy.rawkode.dern.vault/prod";

        let bundle_from_parent = seal(&SealBundle {
            vault,
            epoch: 1,
            env: &env,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 100,
            ttl: 300,
        })
        .unwrap();
        let bundle_from_child = seal(&SealBundle {
            vault,
            epoch: 2,
            env: &env,
            issuer: &child,
            issuer_root: &root,
            issuer_device: &child_cert,
            issuer_chain: std::slice::from_ref(&cert),
            recipient: &recipient,
            now: 110,
            ttl: 300,
        })
        .unwrap();

        VouchedFixture {
            account,
            root,
            cert,
            issuer,
            child,
            anchor,
            machine,
            bundle_from_parent,
            bundle_from_child,
        }
    }

    #[test]
    fn open_with_crl_enforces_revocations_and_expiry() {
        let f = vouched_fixture();
        let revoked_child = BTreeSet::from([f.child.device.id()]);
        let crl_device = issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &f.root,
            revoked: &revoked_child,
            root: f.account.root(),
            now: 115,
            ttl: 60,
        })
        .unwrap();

        let (opened, _) = open_with_crl(
            &f.bundle_from_parent,
            &f.machine,
            &f.anchor,
            &ReplayGuard::default(),
            Some(&crl_device),
            None,
            120,
        )
        .unwrap();
        assert_eq!(opened["API_KEY"], "secret");

        assert!(matches!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &ReplayGuard::default(),
                Some(&crl_device),
                None,
                120,
            ),
            Err(Error::NotAuthorized(_))
        ));
        assert!(matches!(
            open_with_crl(
                &f.bundle_from_parent,
                &f.machine,
                &f.anchor,
                &ReplayGuard::default(),
                Some(&crl_device),
                None,
                176,
            ),
            Err(Error::NotAuthorized(_))
        ));
    }

    #[test]
    fn open_with_crl_enforces_chain_revocations_and_allowed_issuers() {
        let f = vouched_fixture();
        let revoked_parent = BTreeSet::from([f.issuer.device.id()]);
        let crl_root = issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &f.root,
            revoked: &revoked_parent,
            root: f.account.root(),
            now: 115,
            ttl: 120,
        })
        .unwrap();
        assert!(matches!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &ReplayGuard::default(),
                Some(&crl_root),
                None,
                120,
            ),
            Err(Error::NotAuthorized(_))
        ));
        assert!(
            issue_crl(&IssueCrl {
                issuer_did: "did:plc:alice",
                issuer_root: &f.root,
                revoked: &revoked_parent,
                root: f.issuer.device.signer(),
                now: 115,
                ttl: 60,
            })
            .is_err(),
            "a device key is not the root key"
        );

        let only_child = BTreeSet::from([f.child.device.id()]);
        assert!(matches!(
            open_with_crl(
                &f.bundle_from_parent,
                &f.machine,
                &f.anchor,
                &ReplayGuard::default(),
                None,
                Some(&only_child),
                120,
            ),
            Err(Error::NotAuthorized(_))
        ));
        assert!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &ReplayGuard::default(),
                None,
                Some(&only_child),
                120,
            )
            .is_ok()
        );
    }

    fn crl_revoking_child(f: &VouchedFixture, now: u64) -> SignedCrl {
        issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &f.root,
            revoked: &BTreeSet::from([f.child.device.id()]),
            root: f.account.root(),
            now,
            ttl: 60,
        })
        .unwrap()
    }

    /// A CRL in the device-signed form earlier versions issued.
    fn device_signed_crl(
        f: &VouchedFixture,
        keys: &LocalIdentity,
        cert: &DeviceRecord,
        chain: &[DeviceRecord],
        revoked: BTreeSet<DeviceId>,
        now: u64,
    ) -> SignedCrl {
        let mut crl = SignedCrl {
            ty: nsid::CRL.into(),
            issuer_did: "did:plc:alice".into(),
            issuer_root: f.root.clone(),
            issuer_device: Some(cert.clone()),
            issuer_chain: chain.to_vec(),
            revoked,
            issued_at: now,
            expires_at: now + 60,
            sig: Bytes::default(),
        };
        crl.sig = keys.device.signer().sign(crl.transcript().as_bytes());
        crl
    }

    #[test]
    fn device_signed_crls_are_refused() {
        let f = vouched_fixture();
        let child_cert = f.bundle_from_child.issuer_device.clone();

        // A revoked device signs a fresh, empty CRL, holding back the one
        // that revokes it. Even a machine that never saw the revocation
        // refuses it, and with no other CRL the child's bundle is refused.
        let empty = device_signed_crl(
            &f,
            &f.child,
            &child_cert,
            std::slice::from_ref(&f.cert),
            BTreeSet::new(),
            118,
        );
        assert!(matches!(
            verify_crl(&empty, &f.anchor, 120),
            Err(Error::NotAuthorized(_))
        ));
        assert!(matches!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &ReplayGuard::default(),
                Some(&empty),
                None,
                120,
            ),
            Err(Error::NotAuthorized(_))
        ));

        // A stolen device not yet revoked cannot revoke the others, or the
        // machine itself, and lock them out.
        let lockout = device_signed_crl(
            &f,
            &f.child,
            &child_cert,
            std::slice::from_ref(&f.cert),
            BTreeSet::from([f.issuer.device.id(), MachinePublic::of(&f.machine).id()]),
            118,
        );
        assert!(apply_crl(&lockout, &f.anchor, &ReplayGuard::default(), 120).is_err());
    }

    #[test]
    fn revoked_device_cannot_lift_its_revocation_with_its_own_crl() {
        let f = vouched_fixture();
        let revoking = crl_revoking_child(&f, 115);
        let guard = apply_crl(&revoking, &f.anchor, &ReplayGuard::default(), 120).unwrap();
        assert!(guard.revoked.contains(&f.child.device.id()));
        assert_eq!(guard.crl_issued_at, 115);

        // The revoked child signs a fresh, empty CRL: refused.
        let child_cert = f.bundle_from_child.issuer_device.clone();
        let empty = device_signed_crl(
            &f,
            &f.child,
            &child_cert,
            std::slice::from_ref(&f.cert),
            BTreeSet::new(),
            118,
        );
        assert!(matches!(
            apply_crl(&empty, &f.anchor, &guard, 120),
            Err(Error::NotAuthorized(_))
        ));
        assert!(matches!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &guard,
                Some(&empty),
                None,
                120,
            ),
            Err(Error::NotAuthorized(_))
        ));

        // Without any CRL, the remembered revocation still refuses the child.
        assert!(matches!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &guard,
                None,
                None,
                120,
            ),
            Err(Error::NotAuthorized(_))
        ));

        // A later CRL that leaves the child out does not lift the revocation.
        let later = issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &f.root,
            revoked: &BTreeSet::new(),
            root: f.account.root(),
            now: 119,
            ttl: 60,
        })
        .unwrap();
        let merged = apply_crl(&later, &f.anchor, &guard, 120).unwrap();
        assert!(merged.revoked.contains(&f.child.device.id()));
        assert!(
            open_with_crl(
                &f.bundle_from_child,
                &f.machine,
                &f.anchor,
                &merged,
                Some(&later),
                None,
                120,
            )
            .is_err()
        );
    }

    #[test]
    fn older_crl_is_refused_after_a_newer_one_was_applied() {
        let f = vouched_fixture();
        let older = issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &f.root,
            revoked: &BTreeSet::new(),
            root: f.account.root(),
            now: 105,
            ttl: 120,
        })
        .unwrap();
        let newer = crl_revoking_child(&f, 115);
        let guard = apply_crl(&newer, &f.anchor, &ReplayGuard::default(), 120).unwrap();
        assert!(matches!(
            apply_crl(&older, &f.anchor, &guard, 120),
            Err(Error::Rollback(_))
        ));
        assert!(
            open_with_crl(
                &f.bundle_from_parent,
                &f.machine,
                &f.anchor,
                &guard,
                Some(&older),
                None,
                120,
            )
            .is_err()
        );
        // Re-applying the same CRL is idempotent.
        assert_eq!(apply_crl(&newer, &f.anchor, &guard, 120).unwrap(), guard);

        // A CRL dated ahead, within the allowed skew, records no later than
        // now, so the next legitimate CRL is not refused as older.
        let ahead = issue_crl(&IssueCrl {
            issuer_did: "did:plc:alice",
            issuer_root: &f.root,
            revoked: &BTreeSet::new(),
            root: f.account.root(),
            now: 120 + MAX_SKEW,
            ttl: 120,
        })
        .unwrap();
        let skewed = apply_crl(&ahead, &f.anchor, &guard, 120).unwrap();
        assert_eq!(skewed.crl_issued_at, 120);
        let next = crl_revoking_child(&f, 121);
        assert!(apply_crl(&next, &f.anchor, &skewed, 121).is_ok());
    }

    #[test]
    fn crl_revoking_an_issuer_clears_the_epoch_it_set() {
        let f = vouched_fixture();
        let recipient = MachinePublic::of(&f.machine);
        let env = BTreeMap::from([("API_KEY".to_owned(), "secret".to_owned())]);
        let vault = "at:space/did:plc:alice/academy.rawkode.dern.vault/prod";
        let child_cert = f.bundle_from_child.issuer_device.clone();
        let inflated = seal(&SealBundle {
            vault,
            epoch: u64::MAX,
            env: &env,
            issuer: &f.child,
            issuer_root: &f.root,
            issuer_device: &child_cert,
            issuer_chain: std::slice::from_ref(&f.cert),
            recipient: &recipient,
            now: 110,
            ttl: 300,
        })
        .unwrap();
        let (_, locked) = open(
            &inflated,
            &f.machine,
            &f.anchor,
            &ReplayGuard::default(),
            112,
        )
        .unwrap();
        assert_eq!(locked.epoch, u64::MAX);

        let legitimate = seal(&SealBundle {
            vault,
            epoch: 3,
            env: &env,
            issuer: &f.issuer,
            issuer_root: &f.root,
            issuer_device: &f.cert,
            issuer_chain: &[],
            recipient: &recipient,
            now: 130,
            ttl: 300,
        })
        .unwrap();
        assert!(matches!(
            open(&legitimate, &f.machine, &f.anchor, &locked, 140),
            Err(Error::Rollback(_))
        ));

        let revoking = crl_revoking_child(&f, 135);
        let (opened, next) = open_with_crl(
            &legitimate,
            &f.machine,
            &f.anchor,
            &locked,
            Some(&revoking),
            None,
            140,
        )
        .unwrap();
        assert_eq!(opened["API_KEY"], "secret");
        assert_eq!(next.epoch, 3);
        assert_eq!(next.issuers, BTreeSet::from([f.issuer.device.id()]));

        // Bundles issued before the revoked device's bundle stay refused.
        let cleared = apply_crl(&revoking, &f.anchor, &locked, 140).unwrap();
        assert_eq!(cleared.epoch, 0);
        assert_eq!(cleared.digest, None);
        assert!(open(&f.bundle_from_parent, &f.machine, &f.anchor, &cleared, 140).is_err());
    }

    struct EpochFixture {
        issuer: LocalIdentity,
        root: RootRecord,
        cert: DeviceRecord,
        anchor: TrustAnchor,
        machine: DeviceKeys,
        env: BTreeMap<String, String>,
    }

    impl EpochFixture {
        fn new() -> Self {
            let (_account, root, cert, issuer, anchor) = test_issuer();
            Self {
                issuer,
                root,
                cert,
                anchor,
                machine: DeviceKeys::generate(),
                env: BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://x".to_owned())]),
            }
        }

        fn bundle(&self, epoch: u64, now: u64) -> Bundle {
            seal(&SealBundle {
                vault: "at:space/did:plc:alice/academy.rawkode.dern.vault/prod",
                epoch,
                env: &self.env,
                issuer: &self.issuer,
                issuer_root: &self.root,
                issuer_device: &self.cert,
                issuer_chain: &[],
                recipient: &MachinePublic::of(&self.machine),
                now,
                ttl: 60,
            })
            .unwrap()
        }

        fn open(&self, epoch: u64, issued_at: u64, guard: &ReplayGuard) -> Result<ReplayGuard> {
            open(
                &self.bundle(epoch, issued_at),
                &self.machine,
                &self.anchor,
                guard,
                issued_at + 10,
            )
            .map(|(_, next)| next)
        }
    }

    #[test]
    fn bundle_epoch_cannot_jump_past_the_allowed_advance() {
        let f = EpochFixture::new();
        let applied = f.open(3, 100, &ReplayGuard::default()).unwrap();
        assert_eq!(applied.epoch, 3);

        // An inflated epoch from a valid issuer is refused, so the guard stays
        // where legitimate bundles can still pass it.
        assert!(matches!(
            f.open(u64::MAX, 120, &applied),
            Err(Error::Protocol(_))
        ));
        assert!(matches!(
            f.open(3 + MAX_EPOCH_ADVANCE + 1, 120, &applied),
            Err(Error::Protocol(_))
        ));

        // A legitimate advance within the allowance is applied.
        let advanced = f.open(3 + MAX_EPOCH_ADVANCE, 120, &applied).unwrap();
        assert_eq!(advanced.epoch, 3 + MAX_EPOCH_ADVANCE);

        // A machine offline for longer catches up one epoch per period.
        let later = 120 + 2 * EPOCH_ADVANCE_PERIOD;
        let caught_up = f.open(advanced.epoch + 2, later, &advanced).unwrap();
        assert!(matches!(
            f.open(caught_up.epoch + 1, later + 20, &caught_up),
            Err(Error::Protocol(_))
        ));

        // Older bundles are still refused.
        assert!(matches!(
            f.open(3, later, &caught_up),
            Err(Error::Rollback(_))
        ));
    }

    #[test]
    fn a_chain_of_small_epoch_steps_cannot_exceed_the_allowance() {
        let f = EpochFixture::new();
        let mut guard = f.open(3, 100, &ReplayGuard::default()).unwrap();
        // Every bundle in the chain is sealed at the same moment, each one a
        // step ahead of the guard the previous one wrote.
        for step in 1..=MAX_EPOCH_ADVANCE {
            guard = f.open(3 + step, 110, &guard).unwrap();
        }
        assert_eq!(guard.epoch, 3 + MAX_EPOCH_ADVANCE);
        assert!(matches!(
            f.open(guard.epoch + 1, 110, &guard),
            Err(Error::Protocol(_))
        ));
        // Bundles at the epoch reached are still applied.
        let same = f.open(guard.epoch, 120, &guard).unwrap();
        // A day later exactly one more epoch is allowed, not a fresh step.
        let day = 120 + EPOCH_ADVANCE_PERIOD;
        let next = f.open(same.epoch + 1, day, &same).unwrap();
        assert!(matches!(
            f.open(next.epoch + 1, day + 10, &next),
            Err(Error::Protocol(_))
        ));
    }

    #[test]
    fn an_inflated_first_epoch_lapses_after_the_longest_bundle_lifetime() {
        let f = EpochFixture::new();
        // The first bundle a fresh machine applies has nothing to be measured
        // against, so its epoch is taken as given.
        let inflated = f.open(u64::MAX, 100, &ReplayGuard::default()).unwrap();
        assert_eq!(inflated.epoch, u64::MAX);

        // While that bundle could still be live, lower epochs are refused.
        assert!(matches!(
            f.open(5, 100 + MAX_TTL, &inflated),
            Err(Error::Rollback(_))
        ));

        // Once it cannot be, its epoch floor lapses and a legitimate bundle at
        // the real epoch is applied, and the guard is measured from there.
        let recovered = f.open(5, 101 + MAX_TTL, &inflated).unwrap();
        assert_eq!(recovered.epoch, 5);
        assert!(matches!(
            f.open(4, 102 + MAX_TTL, &recovered),
            Err(Error::Rollback(_))
        ));
        assert!(matches!(
            f.open(u64::MAX, 102 + MAX_TTL, &recovered),
            Err(Error::Protocol(_))
        ));

        // A bundle older than the one applied is still refused after the lapse.
        assert!(matches!(
            f.open(5, 100 + MAX_TTL, &recovered),
            Err(Error::Rollback(_))
        ));
    }

    #[test]
    fn a_rotation_burst_past_the_allowance_recovers_when_the_floor_lapses() {
        let f = EpochFixture::new();
        let applied = f.open(3, 100, &ReplayGuard::default()).unwrap();
        let burst = 3 + MAX_EPOCH_ADVANCE + 10;
        assert!(matches!(
            f.open(burst, 200, &applied),
            Err(Error::Protocol(_))
        ));
        let recovered = f.open(burst, 101 + MAX_TTL, &applied).unwrap();
        assert_eq!(recovered.epoch, burst);
    }
}
