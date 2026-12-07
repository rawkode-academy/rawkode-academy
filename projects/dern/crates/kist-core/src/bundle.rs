//! Machine bundles: an environment's secrets sealed to one machine's key, for
//! push-based delivery through git, an OCI registry or a file copy.
//!
//! A machine has no atproto account. It holds an ML-DSA-65 + X-Wing key pair
//! and is configured with a [`TrustAnchor`]: the DID and root key fingerprint
//! of the account whose devices may issue bundles to it. A bundle carries the
//! issuer's root record and device certificate, so it verifies offline.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::cert;
use crate::crypto::{KemPublicKey, Sealed, VerifyingKey};
use crate::encoding::{Bytes, Transcript, b64, hex, sha256, unb64};
use crate::keys::{DeviceId, DeviceKeys, LocalIdentity};
use crate::nsid;
use crate::records::{DeviceRecord, RootRecord};
use crate::{Error, Result};

const MACHINE_PREFIX: &str = "kist-machine:";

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

    /// Encodes as `kist-machine:<base64url json>`.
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
    /// First 16 bytes of SHA-256 of its root key, hex.
    pub fingerprint: String,
}

impl TrustAnchor {
    /// The anchor for an account's root key.
    #[must_use]
    pub fn for_root(did: &str, root_key: &[u8]) -> Self {
        Self {
            did: did.into(),
            fingerprint: hex(&sha256(root_key)[..16]),
        }
    }

    /// Parses `<did>#<fingerprint>`.
    pub fn parse(s: &str) -> Result<Self> {
        let (did, fp) = s
            .trim()
            .split_once('#')
            .ok_or_else(|| Error::malformed("trust anchor", "expected <did>#<fingerprint>"))?;
        Ok(Self {
            did: did.into(),
            fingerprint: fp.to_ascii_lowercase(),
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
    /// X-Wing ciphertext.
    pub enc: Bytes,
    /// Sealed environment.
    pub ct: Bytes,
    /// Issuing device's signature.
    pub sig: Bytes,
}

impl Bundle {
    fn context(&self) -> Vec<u8> {
        let mut t = Transcript::new("kist/v1/bundle-context");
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
        let mut t = Transcript::new("kist/v1/bundle");
        t.append("context", &self.context())
            .append("enc", self.enc.as_slice())
            .append("ct", self.ct.as_slice());
        t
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
    /// Recipient machine.
    pub recipient: &'a MachinePublic,
    /// Unix seconds.
    pub now: u64,
    /// Lifetime in seconds.
    pub ttl: u64,
}

/// Seals and signs a bundle.
pub fn seal(args: &SealBundle<'_>) -> Result<Bundle> {
    let mut b = Bundle {
        ty: nsid::BUNDLE.into(),
        vault: args.vault.into(),
        epoch: args.epoch,
        issued_at: args.now,
        expires_at: args.now + args.ttl,
        recipient: args.recipient.id(),
        issuer_did: args.issuer.did.clone(),
        issuer_root: args.issuer_root.clone(),
        issuer_device: args.issuer_device.clone(),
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

/// Verifies a bundle against the machine's trust anchor and opens it.
pub fn open(
    bundle: &Bundle,
    machine: &DeviceKeys,
    anchor: &TrustAnchor,
    now: u64,
) -> Result<BTreeMap<String, String>> {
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
    let root = VerifyingKey::from_bytes(&bundle.issuer_root.root_key)?;
    root.verify(
        "root record",
        bundle.issuer_root.transcript(&anchor.did).as_bytes(),
        &bundle.issuer_root.sig,
    )?;
    let device = cert::verify_device(&anchor.did, &root, &bundle.issuer_device)?;
    device
        .public
        .sign
        .verify("bundle", bundle.transcript().as_bytes(), &bundle.sig)?;
    if bundle.recipient != machine.id() {
        return Err(Error::NotAuthorized(
            "bundle is for a different machine".into(),
        ));
    }
    if now > bundle.expires_at {
        return Err(Error::NotAuthorized("bundle has expired".into()));
    }
    let ctx = bundle.context();
    let plain = Zeroizing::new(machine.open(
        "bundle",
        &ctx,
        &ctx,
        &Sealed {
            enc: bundle.enc.clone(),
            ct: bundle.ct.clone(),
        },
    )?);
    serde_json::from_slice(&plain).map_err(|e| Error::malformed("bundle env", e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{AccountKeys, DeviceKind};

    #[test]
    fn bundles_open_only_for_their_machine_and_anchor() {
        let account = AccountKeys::generate();
        let device = DeviceKeys::generate();
        let issuer = LocalIdentity {
            did: "did:alice".into(),
            device: device.clone(),
            kind: DeviceKind::Full,
            name: "laptop".into(),
            account: Some(account.clone()),
        };
        let root = cert::sign_root("did:alice", &account, 1);
        let cert = cert::certify_device(
            "did:alice",
            account.root(),
            &device.public(),
            "laptop",
            DeviceKind::Full,
            1,
        );
        let machine = DeviceKeys::generate();
        let recipient = MachinePublic::decode(&MachinePublic::of(&machine).encode()).unwrap();
        let env = BTreeMap::from([("DATABASE_URL".to_owned(), "postgres://x".to_owned())]);
        let b = seal(&SealBundle {
            vault: "at:space/did:alice/rawkode.academy.kist.vault/prod",
            epoch: 1,
            env: &env,
            issuer: &issuer,
            issuer_root: &root,
            issuer_device: &cert,
            recipient: &recipient,
            now: 100,
            ttl: 60,
        })
        .unwrap();
        let anchor = TrustAnchor::parse(
            &TrustAnchor::for_root("did:alice", root.root_key.as_slice()).to_string(),
        )
        .unwrap();
        assert_eq!(open(&b, &machine, &anchor, 120).unwrap(), env);
        assert!(open(&b, &machine, &anchor, 161).is_err(), "expired");
        assert!(
            open(&b, &DeviceKeys::generate(), &anchor, 120).is_err(),
            "other machine"
        );
        let other = TrustAnchor::for_root(
            "did:alice",
            AccountKeys::generate().root().verifying_key().as_slice(),
        );
        assert!(open(&b, &machine, &other, 120).is_err(), "other anchor");
    }
}
