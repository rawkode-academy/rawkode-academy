//! Pairing tickets and the iroh endpoints on each side.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, RelayMode};
use kist_core::pairing::PairingSecret;
use kist_core::{Error, Result};
use serde::{Deserialize, Serialize};

use crate::ALPN;
use crate::channel::IrohChannel;

const TICKET_PREFIX: &str = "kistpair:";
/// Sent by the dialing side first, so the listener sees the stream.
const PREAMBLE: &[u8] = b"KIST1";

fn io(e: impl std::fmt::Display) -> Error {
    Error::port("iroh", e)
}

/// How the endpoints find each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelayChoice {
    /// n0's public relays and address lookup: works across networks.
    Public,
    /// Direct connections only, using local addresses: same machine or LAN.
    LocalOnly,
}

async fn bind(relay: RelayChoice, alpns: Vec<Vec<u8>>) -> Result<Endpoint> {
    let builder = match relay {
        RelayChoice::Public => Endpoint::builder(presets::N0),
        RelayChoice::LocalOnly => {
            Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled)
        }
    };
    builder.alpns(alpns).bind().await.map_err(io)
}

/// What the joiner shows: where to reach it, and the pairing secret.
#[derive(Debug, Clone)]
pub struct PairingTicket {
    /// The joiner's iroh address.
    pub addr: EndpointAddr,
    /// The pairing secret.
    pub secret: PairingSecret,
}

#[derive(Serialize, Deserialize)]
struct TicketWire {
    addr: EndpointAddr,
    secret: String,
}

impl PairingTicket {
    /// Encodes as `kistpair:<base64url json>`, suitable for a QR code.
    #[must_use]
    pub fn encode(&self) -> String {
        let wire = TicketWire {
            addr: self.addr.clone(),
            secret: URL_SAFE_NO_PAD.encode(self.secret.expose()),
        };
        format!(
            "{TICKET_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&wire).expect("serializes"))
        )
    }

    /// Parses [`PairingTicket::encode`] output.
    pub fn decode(s: &str) -> Result<Self> {
        let body = s.trim().strip_prefix(TICKET_PREFIX).ok_or_else(|| {
            Error::malformed("pairing ticket", format!("must start with {TICKET_PREFIX}"))
        })?;
        let raw = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|e| Error::malformed("pairing ticket", e))?;
        let wire: TicketWire =
            serde_json::from_slice(&raw).map_err(|e| Error::malformed("pairing ticket", e))?;
        let secret: [u8; 32] = URL_SAFE_NO_PAD
            .decode(wire.secret)
            .ok()
            .and_then(|s| s.try_into().ok())
            .ok_or_else(|| Error::malformed("pairing ticket", "bad secret"))?;
        Ok(Self {
            addr: wire.addr,
            secret: PairingSecret::from_bytes(secret),
        })
    }
}

/// The new device's listening endpoint.
pub struct JoinerListener {
    endpoint: Endpoint,
    ticket: PairingTicket,
}

fn loopback_if_unspecified(addr: SocketAddr) -> SocketAddr {
    match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            SocketAddr::new(Ipv4Addr::LOCALHOST.into(), addr.port())
        }
        IpAddr::V6(ip) if ip.is_unspecified() => {
            SocketAddr::new(Ipv6Addr::LOCALHOST.into(), addr.port())
        }
        _ => addr,
    }
}

impl JoinerListener {
    /// Binds an endpoint and builds a ticket with a fresh secret.
    pub async fn bind(relay: RelayChoice) -> Result<Self> {
        let endpoint = bind(relay, vec![ALPN.to_vec()]).await?;
        let addr = match relay {
            RelayChoice::Public => {
                endpoint.online().await;
                endpoint.addr()
            }
            RelayChoice::LocalOnly => endpoint
                .bound_sockets()
                .into_iter()
                .map(loopback_if_unspecified)
                .fold(EndpointAddr::new(endpoint.id()), EndpointAddr::with_ip_addr),
        };
        Ok(Self {
            endpoint,
            ticket: PairingTicket {
                addr,
                secret: PairingSecret::generate(),
            },
        })
    }

    /// The ticket to show the sponsor.
    #[must_use]
    pub fn ticket(&self) -> &PairingTicket {
        &self.ticket
    }

    /// Waits for the sponsor to connect.
    pub async fn accept(&self) -> Result<IrohChannel> {
        let incoming = self
            .endpoint
            .accept()
            .await
            .ok_or_else(|| Error::port("iroh", "endpoint closed"))?;
        let conn = incoming.await.map_err(io)?;
        let (send, mut recv) = conn.accept_bi().await.map_err(io)?;
        let mut preamble = [0u8; PREAMBLE.len()];
        recv.read_exact(&mut preamble).await.map_err(io)?;
        if preamble != PREAMBLE {
            return Err(Error::Protocol("unexpected pairing preamble".into()));
        }
        Ok(IrohChannel::new(conn, send, recv))
    }

    /// Closes the endpoint, flushing pending data.
    pub async fn close(self) {
        self.endpoint.close().await;
    }
}

/// Dials a joiner from its ticket. Returns the channel and the endpoint,
/// which must stay alive until pairing completes.
pub async fn connect_to_joiner(
    ticket: &PairingTicket,
    relay: RelayChoice,
) -> Result<(IrohChannel, Endpoint)> {
    let endpoint = bind(relay, vec![]).await?;
    let conn = endpoint
        .connect(ticket.addr.clone(), ALPN)
        .await
        .map_err(io)?;
    let (mut send, recv) = conn.open_bi().await.map_err(io)?;
    send.write_all(PREAMBLE).await.map_err(io)?;
    Ok((IrohChannel::new(conn, send, recv), endpoint))
}
