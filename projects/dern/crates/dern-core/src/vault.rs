//! Vaults, their per-epoch keys and the envelopes that distribute them.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::{KemPublicKey, Opener, Sealed, Signer, SymmetricKey, VerifyingKey};
use crate::encoding::Bytes;
use crate::keys::DeviceId;
use crate::nsid;
use crate::records::{AuthorRef, EnvelopeRecord, types};
use crate::{Error, Result};

/// A vault's address: an atproto space reference,
/// `at:space/<authority did>/<space type>/<space key>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VaultRef(String);

fn is_valid_did(did: &str) -> bool {
    if let Some(plc) = did.strip_prefix("did:plc:") {
        return !plc.is_empty()
            && plc.len() <= 64
            && plc
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    }
    if let Some(web) = did.strip_prefix("did:web:") {
        if web.is_empty()
            || web.len() > 259
            || web.contains("..")
            || web.chars().any(|c| {
                c.is_whitespace() || c.is_control() || matches!(c, '?' | '#' | '\\' | '/' | '@')
            })
        {
            return false;
        }
        let host = if let Some((h, port)) = web.split_once("%3A").or_else(|| web.split_once("%3a"))
        {
            if port.is_empty()
                || port.len() > 5
                || !port.bytes().all(|b| b.is_ascii_digit())
                || matches!(port.parse::<u16>(), Ok(0) | Err(_))
            {
                return false;
            }
            h
        } else {
            web
        };
        if host.is_empty() || host.len() > 253 || host.contains('%') || host.contains(':') {
            return false;
        }
        return host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
    }
    false
}

fn is_valid_skey(skey: &str) -> bool {
    !skey.is_empty()
        && skey.len() <= 256
        && skey != "."
        && !skey.contains("..")
        && !skey
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#' | '\\' | '/'))
}

impl VaultRef {
    /// Parses and validates a space reference of Dern's space type.
    pub fn parse(s: &str) -> Result<Self> {
        let rest = s
            .strip_prefix("at:space/")
            .ok_or_else(|| Error::malformed("vault ref", "must start with at:space/"))?;
        let parts: Vec<&str> = rest.split('/').collect();
        match parts.as_slice() {
            [did, ty, skey]
                if is_valid_did(did) && *ty == nsid::VAULT_SPACE && is_valid_skey(skey) =>
            {
                Ok(Self(s.to_owned()))
            }
            _ => Err(Error::malformed(
                "vault ref",
                format!("not a valid {} space: {s}", nsid::VAULT_SPACE),
            )),
        }
    }

    /// The space authority's DID.
    #[must_use]
    pub fn authority(&self) -> &str {
        self.0["at:space/".len()..]
            .split('/')
            .next()
            .unwrap_or_default()
    }

    /// The space key.
    #[must_use]
    pub fn skey(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or_default()
    }

    /// The full reference string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for VaultRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The symmetric key of one vault epoch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultKey(pub SymmetricKey);

impl VaultKey {
    /// Generates a key for a new epoch.
    #[must_use]
    pub fn generate() -> Self {
        Self(SymmetricKey::generate())
    }
}

/// Who an envelope is addressed to.
#[derive(Debug, Clone)]
pub struct Recipient<'a> {
    /// Recipient account.
    pub did: &'a str,
    /// Recipient device, or `None` for the account key.
    pub device: Option<&'a DeviceId>,
    /// The key to encrypt to.
    pub kem: &'a KemPublicKey,
}

/// Wraps a vault key to one recipient and signs the envelope.
pub fn wrap_key(
    vault: &VaultRef,
    epoch: u64,
    key: &VaultKey,
    recipient: &Recipient<'_>,
    author: &AuthorRef,
    signer: &dyn Signer,
) -> Result<EnvelopeRecord> {
    let ctx = EnvelopeRecord::context(vault.as_str(), epoch, recipient.did, recipient.device);
    let sealed = recipient.kem.seal(&ctx, &ctx, key.0.expose())?;
    let mut rec = EnvelopeRecord {
        ty: types::ENVELOPE.into(),
        vault: vault.as_str().into(),
        epoch,
        recipient_did: recipient.did.into(),
        recipient_device: recipient.device.cloned(),
        enc: sealed.enc,
        ct: sealed.ct,
        author: author.clone(),
        sig: Bytes::default(),
    };
    rec.sig = signer.sign(rec.transcript().as_bytes());
    Ok(rec)
}

/// Verifies an envelope's signature against its author's device key.
pub fn verify_envelope(rec: &EnvelopeRecord, author_key: &VerifyingKey) -> Result<()> {
    author_key.verify("envelope", rec.transcript().as_bytes(), &rec.sig)
}

/// Opens an envelope addressed to `opener`.
pub fn open_envelope(rec: &EnvelopeRecord, opener: &dyn Opener) -> Result<VaultKey> {
    let ctx = EnvelopeRecord::context(
        &rec.vault,
        rec.epoch,
        &rec.recipient_did,
        rec.recipient_device.as_ref(),
    );
    let pt = opener.open(
        "envelope",
        &ctx,
        &ctx,
        &Sealed {
            enc: rec.enc.clone(),
            ct: rec.ct.clone(),
        },
    )?;
    if pt.len() != 32 {
        return Err(Error::Decrypt("envelope"));
    }
    let mut raw = Zeroizing::new([0u8; 32]);
    raw.copy_from_slice(&pt);
    Ok(VaultKey(SymmetricKey::from_bytes(*raw)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::DeviceKeys;

    fn vault() -> VaultRef {
        VaultRef::parse("at:space/did:plc:a/academy.rawkode.dern.vault/3abc").unwrap()
    }

    #[test]
    fn parses_space_refs() {
        let v = vault();
        assert_eq!(v.authority(), "did:plc:a");
        assert_eq!(v.skey(), "3abc");
        assert!(
            VaultRef::parse("at:space/did:web:example.com/academy.rawkode.dern.vault/v1").is_ok()
        );
        assert!(
            VaultRef::parse("at:space/did:web:example.com%3A8443/academy.rawkode.dern.vault/v1")
                .is_ok()
        );
        for bad in [
            "at:space/did:plc:a/app.bsky.group/x",
            "at:space/did:other:a/academy.rawkode.dern.vault/x",
            "at:space/did:plc:/academy.rawkode.dern.vault/x",
            "at:space/did:plc:A/academy.rawkode.dern.vault/x",
            "at:space/did:plc:a_b/academy.rawkode.dern.vault/x",
            "at:space/did:web:user@evil.com/academy.rawkode.dern.vault/x",
            "at:space/did:web:evil.com?x=1/academy.rawkode.dern.vault/x",
            "at:space/did:web:evil.com#frag/academy.rawkode.dern.vault/x",
            "at:space/did:web:../academy.rawkode.dern.vault/x",
            "at:space/did:plc:a/academy.rawkode.dern.vault/",
            "at:space/did:plc:a/academy.rawkode.dern.vault/..",
            "at:space/did:plc:a/academy.rawkode.dern.vault/a..b",
            "at:space/did:plc:a/academy.rawkode.dern.vault/a?b",
            "at:space/did:plc:a/academy.rawkode.dern.vault/a#b",
            "at:space/did:plc:a/academy.rawkode.dern.vault/a\\b",
            "at:space/did:plc:a/academy.rawkode.dern.vault/a b",
            "at:space/did:plc:a/academy.rawkode.dern.vault/a\0b",
        ] {
            assert!(VaultRef::parse(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn envelopes_round_trip_and_bind_their_recipient() {
        let author = DeviceKeys::generate();
        let bob = DeviceKeys::generate();
        let key = VaultKey::generate();
        let author_ref = AuthorRef {
            did: "did:plc:a".into(),
            device: author.id(),
        };
        let bob_id = bob.id();
        let bob_kem = bob.public().kem;
        let rec = wrap_key(
            &vault(),
            3,
            &key,
            &Recipient {
                did: "did:plc:b",
                device: Some(&bob_id),
                kem: &bob_kem,
            },
            &author_ref,
            author.signer(),
        )
        .unwrap();
        verify_envelope(&rec, &author.public().sign).unwrap();
        assert_eq!(open_envelope(&rec, bob.opener()).unwrap(), key);

        let mut moved = rec.clone();
        moved.epoch = 4;
        assert!(open_envelope(&moved, bob.opener()).is_err());
        assert!(verify_envelope(&moved, &author.public().sign).is_err());
    }
}
