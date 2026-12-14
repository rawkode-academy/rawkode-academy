//! Pairing tickets.

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dern_core::pairing::PairingSecret;
use dern_core::{Error, Result};
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

const TICKET_PREFIX: &str = "dernpair:";
/// Names the pairing protocol as well as the ticket layout: version 3 tickets
/// pair with the committed-nonce, root-bound handshake, which version 2 peers
/// cannot speak, so each side refuses the other's ticket before any message.
const TICKET_VERSION: u8 = 3;
const FLAG_EXPIRES: u8 = 1 << 0;
const FLAG_DID_HINT: u8 = 1 << 1;
const DEFAULT_TTL_SECS: u64 = 15 * 60;
const MAX_TTL_SECS: u64 = 24 * 60 * 60;
const CHECKSUM_DOMAIN: &[u8] = b"dern/v2/pairing-ticket";
const MAX_DID_HINT_LEN: usize = 512;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn checksum(payload: &[u8]) -> [u8; 4] {
    let mut h = Sha256::new();
    h.update(CHECKSUM_DOMAIN);
    h.update(payload);
    let digest = h.finalize();
    [digest[0], digest[1], digest[2], digest[3]]
}

fn validate_did_hint(did: &str) -> Result<()> {
    if !did.starts_with("did:")
        || did.len() > MAX_DID_HINT_LEN
        || did.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Error::malformed("pairing ticket", "invalid DID hint"));
    }
    Ok(())
}

/// What one device shows and the other scans or pastes: the pairing secret,
/// carrying an expiry timestamp and optionally an expected account DID hint.
#[derive(Debug, Clone)]
pub struct PairingTicket {
    /// The pairing secret.
    pub secret: PairingSecret,
    /// Expiry timestamp in Unix seconds.
    pub expires_at: Option<u64>,
    /// Optional expected account DID hint.
    pub did_hint: Option<String>,
}

impl PairingTicket {
    /// A ticket with a fresh secret and a 15-minute expiry.
    #[must_use]
    pub fn generate() -> Self {
        let now = now_secs();
        Self {
            secret: PairingSecret::generate(),
            expires_at: Some(now.saturating_add(DEFAULT_TTL_SECS)),
            did_hint: None,
        }
    }

    /// Sets or clears the ticket expiry timestamp (Unix seconds).
    #[must_use]
    pub fn with_expires_at(mut self, expires_at: Option<u64>) -> Self {
        self.expires_at = expires_at;
        self
    }

    /// Sets an account DID hint for the peer to verify before pairing.
    #[must_use]
    pub fn with_did_hint(mut self, did: impl Into<String>) -> Self {
        self.did_hint = Some(did.into());
        self
    }

    /// Encodes as `dernpair:<base64url payload>` with version, flags, secret,
    /// optional expiry/DID hint, and a 4-byte SHA-256 checksum, wrapped in
    /// [`Zeroizing`].
    #[must_use]
    pub fn encode(&self) -> Zeroizing<String> {
        let mut flags = 0u8;
        if self.expires_at.is_some() {
            flags |= FLAG_EXPIRES;
        }
        if self.did_hint.is_some() {
            flags |= FLAG_DID_HINT;
        }
        let did_len = self.did_hint.as_ref().map_or(0, String::len);
        let mut raw = Zeroizing::new(Vec::with_capacity(38 + 8 + 2 + did_len));
        raw.push(TICKET_VERSION);
        raw.push(flags);
        raw.extend_from_slice(self.secret.expose());
        if let Some(exp) = self.expires_at {
            raw.extend_from_slice(&exp.to_be_bytes());
        }
        if let Some(did) = &self.did_hint {
            let len = u16::try_from(did.len()).unwrap_or(u16::MAX);
            raw.extend_from_slice(&len.to_be_bytes());
            raw.extend_from_slice(&did.as_bytes()[..usize::from(len)]);
        }
        let sum = checksum(&raw);
        raw.extend_from_slice(&sum);

        let mut b64 = Zeroizing::new(String::with_capacity((raw.len() * 4).div_ceil(3) + 4));
        URL_SAFE_NO_PAD.encode_string(&*raw, &mut b64);

        let mut out = Zeroizing::new(String::with_capacity(TICKET_PREFIX.len() + b64.len()));
        out.push_str(TICKET_PREFIX);
        out.push_str(&b64);
        out
    }

    /// Parses [`PairingTicket::encode`] output and checks expiry against the
    /// system clock.
    pub fn decode(s: &str) -> Result<Self> {
        Self::decode_at(s, now_secs())
    }

    /// Parses [`PairingTicket::encode`] output and checks mandatory expiry
    /// against `now` (Unix seconds).
    pub fn decode_at(s: &str, now: u64) -> Result<Self> {
        let body = s.trim().strip_prefix(TICKET_PREFIX).ok_or_else(|| {
            Error::malformed("pairing ticket", format!("must start with {TICKET_PREFIX}"))
        })?;
        let mut raw = Zeroizing::new(Vec::with_capacity(body.len()));
        URL_SAFE_NO_PAD
            .decode_vec(body, &mut raw)
            .map_err(|_| Error::malformed("pairing ticket", "bad base64url encoding"))?;

        // Minimum: version (1) + flags (1) + secret (32) + checksum (4) = 38 bytes.
        if raw.len() < 38 {
            return Err(Error::malformed(
                "pairing ticket",
                "ticket payload is too short",
            ));
        }
        let (payload, tag) = raw.split_at(raw.len() - 4);
        if checksum(payload) != tag {
            return Err(Error::malformed("pairing ticket", "bad checksum"));
        }

        let version = payload[0];
        if version != TICKET_VERSION {
            return Err(Error::malformed(
                "pairing ticket",
                format!(
                    "unsupported ticket version {version} (this device pairs with version \
                     {TICKET_VERSION}); update Dern on both devices"
                ),
            ));
        }
        let flags = payload[1];
        if flags & !(FLAG_EXPIRES | FLAG_DID_HINT) != 0 {
            return Err(Error::malformed("pairing ticket", "unknown ticket flags"));
        }

        let mut secret = Zeroizing::new([0u8; 32]);
        secret.copy_from_slice(&payload[2..34]);
        let mut pos = 34;

        let expires_at = if flags & FLAG_EXPIRES != 0 {
            let end = pos + 8;
            let slice = payload
                .get(pos..end)
                .ok_or_else(|| Error::malformed("pairing ticket", "truncated expiry"))?;
            pos = end;
            Some(u64::from_be_bytes(slice.try_into().expect("8 bytes")))
        } else {
            None
        };

        let did_hint = if flags & FLAG_DID_HINT != 0 {
            let len_end = pos + 2;
            let len_slice = payload
                .get(pos..len_end)
                .ok_or_else(|| Error::malformed("pairing ticket", "truncated DID hint"))?;
            let did_len = usize::from(u16::from_be_bytes(len_slice.try_into().expect("2 bytes")));
            pos = len_end;
            let end = pos + did_len;
            let did_bytes = payload
                .get(pos..end)
                .ok_or_else(|| Error::malformed("pairing ticket", "truncated DID hint"))?;
            pos = end;
            let did = std::str::from_utf8(did_bytes)
                .map_err(|_| Error::malformed("pairing ticket", "invalid UTF-8 in DID hint"))?
                .to_owned();
            validate_did_hint(&did)?;
            Some(did)
        } else {
            None
        };

        if pos != payload.len() {
            return Err(Error::malformed(
                "pairing ticket",
                "trailing bytes in ticket",
            ));
        }

        let Some(exp) = expires_at else {
            return Err(Error::Protocol(
                "pairing ticket must include an expiry".into(),
            ));
        };
        if now > exp {
            return Err(Error::Protocol("pairing ticket has expired".into()));
        }
        if exp > now.saturating_add(MAX_TTL_SECS) {
            return Err(Error::Protocol(
                "pairing ticket expiry exceeds maximum lifetime".into(),
            ));
        }

        Ok(Self {
            secret: PairingSecret::from_bytes(*secret),
            expires_at: Some(exp),
            did_hint,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_with_metadata_and_refuses_junk() {
        let t = PairingTicket::generate()
            .with_expires_at(Some(2_000))
            .with_did_hint("did:plc:alice1234567890abcdef12");
        let encoded = t.encode();
        let back = PairingTicket::decode_at(&encoded, 1_500).unwrap();
        assert_eq!(back.secret.expose(), t.secret.expose());
        assert_eq!(back.expires_at, Some(2_000));
        assert_eq!(
            back.did_hint.as_deref(),
            Some("did:plc:alice1234567890abcdef12")
        );

        let default_ticket = PairingTicket::generate();
        assert!(default_ticket.expires_at.is_some());
        assert!(default_ticket.encode().len() <= 80);
        let back_default = PairingTicket::decode(&default_ticket.encode()).unwrap();
        assert_eq!(back_default.secret.expose(), default_ticket.secret.expose());
        assert_eq!(back_default.expires_at, default_ticket.expires_at);
        assert_eq!(back_default.did_hint, None);

        assert!(PairingTicket::decode("dernpair:AAAA").is_err());
        assert!(PairingTicket::decode("nope").is_err());
    }

    #[test]
    fn rejects_missing_unbounded_expired_and_tampered_tickets() {
        let missing_expiry = PairingTicket::generate().with_expires_at(None);
        assert!(matches!(
            PairingTicket::decode(&missing_expiry.encode()),
            Err(Error::Protocol(_))
        ));

        let unbounded = PairingTicket::generate().with_expires_at(Some(u64::MAX));
        assert!(matches!(
            PairingTicket::decode_at(&unbounded.encode(), 1_000),
            Err(Error::Protocol(_))
        ));

        let t = PairingTicket::generate().with_expires_at(Some(1_000));
        let encoded = t.encode();
        assert!(PairingTicket::decode_at(&encoded, 1_000).is_ok());
        assert!(matches!(
            PairingTicket::decode_at(&encoded, 1_001),
            Err(Error::Protocol(_))
        ));

        // Flip one character near the middle of the base64 body.
        let mut tampered = encoded.as_str().to_owned();
        let idx = TICKET_PREFIX.len() + 5;
        let replacement = if tampered.as_bytes()[idx] == b'A' {
            "B"
        } else {
            "A"
        };
        tampered.replace_range(idx..=idx, replacement);
        assert!(PairingTicket::decode_at(&tampered, 500).is_err());
    }

    #[test]
    fn refuses_tickets_from_the_previous_pairing_protocol() {
        // A version 2 ticket, as a device without the committed-nonce,
        // root-bound handshake shows it, with a valid checksum.
        let mut raw = vec![2u8, FLAG_EXPIRES];
        raw.extend_from_slice(&[7u8; 32]);
        raw.extend_from_slice(&1_000u64.to_be_bytes());
        let sum = checksum(&raw);
        raw.extend_from_slice(&sum);
        let old = format!("{TICKET_PREFIX}{}", URL_SAFE_NO_PAD.encode(&raw));

        let Err(Error::Malformed { detail, .. }) = PairingTicket::decode_at(&old, 500) else {
            panic!("a version 2 ticket must be refused as malformed");
        };
        assert!(detail.contains("unsupported ticket version 2"), "{detail}");
        assert!(detail.contains("update Dern"), "{detail}");

        let current = PairingTicket::generate()
            .with_expires_at(Some(1_000))
            .encode();
        let payload = URL_SAFE_NO_PAD
            .decode(current.strip_prefix(TICKET_PREFIX).unwrap())
            .unwrap();
        assert_eq!(payload[0], 3);
    }
}
