//! Pairing tickets.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dern_core::pairing::PairingSecret;
use dern_core::{Error, Result};

const TICKET_PREFIX: &str = "dernpair:";

/// What one device shows and the other scans or pastes: the pairing secret.
/// It says nothing about where the devices are, because both reach the
/// account's PDS.
#[derive(Debug, Clone)]
pub struct PairingTicket {
    /// The pairing secret.
    pub secret: PairingSecret,
}

impl PairingTicket {
    /// A ticket with a fresh secret.
    #[must_use]
    pub fn generate() -> Self {
        Self {
            secret: PairingSecret::generate(),
        }
    }

    /// Encodes as `dernpair:<base64url secret>`, short enough for a small QR
    /// code.
    #[must_use]
    pub fn encode(&self) -> String {
        format!(
            "{TICKET_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(self.secret.expose())
        )
    }

    /// Parses [`PairingTicket::encode`] output.
    pub fn decode(s: &str) -> Result<Self> {
        let body = s.trim().strip_prefix(TICKET_PREFIX).ok_or_else(|| {
            Error::malformed("pairing ticket", format!("must start with {TICKET_PREFIX}"))
        })?;
        let secret: [u8; 32] = URL_SAFE_NO_PAD
            .decode(body)
            .ok()
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| {
                Error::malformed(
                    "pairing ticket",
                    "bad secret (tickets from Dern before PDS pairing no longer work)",
                )
            })?;
        Ok(Self {
            secret: PairingSecret::from_bytes(secret),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_refuses_junk() {
        let t = PairingTicket::generate();
        let back = PairingTicket::decode(&t.encode()).unwrap();
        assert_eq!(back.secret.expose(), t.secret.expose());
        assert!(t.encode().len() < 60);
        assert!(PairingTicket::decode("dernpair:AAAA").is_err());
        assert!(PairingTicket::decode("nope").is_err());
    }
}
