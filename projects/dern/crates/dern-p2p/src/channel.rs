//! Message pipes for pairing.

use async_trait::async_trait;
use dern_core::pairing::PairingMessage;
use dern_core::{Error, Result};
use tokio::sync::mpsc;

/// Largest pairing message accepted, in bytes.
const MAX_MESSAGE: usize = 256 * 1024;

/// Carries pairing messages between the two devices.
#[async_trait]
pub trait PairingChannel: Send {
    /// Sends one message.
    async fn send(&mut self, msg: &PairingMessage) -> Result<()>;
    /// Receives one message.
    async fn recv(&mut self) -> Result<PairingMessage>;
    /// Signals that no more messages will be sent and waits briefly for the
    /// peer to do the same, so the last message is delivered.
    async fn finish(&mut self) -> Result<()> {
        Ok(())
    }
}

/// A [`PairingChannel`] over one iroh bidirectional QUIC stream, with
/// length-prefixed JSON frames.
pub struct IrohChannel {
    send: iroh::endpoint::SendStream,
    recv: iroh::endpoint::RecvStream,
    // Kept to hold the connection open and to close it cleanly.
    conn: iroh::endpoint::Connection,
}

impl IrohChannel {
    pub(crate) fn new(
        conn: iroh::endpoint::Connection,
        send: iroh::endpoint::SendStream,
        recv: iroh::endpoint::RecvStream,
    ) -> Self {
        Self { send, recv, conn }
    }
}

fn io(e: impl std::fmt::Display) -> Error {
    Error::port("iroh", e)
}

#[async_trait]
impl PairingChannel for IrohChannel {
    async fn send(&mut self, msg: &PairingMessage) -> Result<()> {
        let body = serde_json::to_vec(msg).map_err(|e| Error::malformed("pairing message", e))?;
        let len = u32::try_from(body.len()).map_err(io)?;
        self.send.write_all(&len.to_be_bytes()).await.map_err(io)?;
        self.send.write_all(&body).await.map_err(io)
    }

    async fn recv(&mut self) -> Result<PairingMessage> {
        let mut len = [0u8; 4];
        self.recv.read_exact(&mut len).await.map_err(io)?;
        let len = u32::from_be_bytes(len) as usize;
        if len > MAX_MESSAGE {
            return Err(Error::Protocol(format!(
                "pairing message of {len} bytes is too large"
            )));
        }
        let mut body = vec![0u8; len];
        self.recv.read_exact(&mut body).await.map_err(io)?;
        serde_json::from_slice(&body).map_err(|e| Error::malformed("pairing message", e))
    }

    async fn finish(&mut self) -> Result<()> {
        self.send.finish().map_err(io)?;
        // Wait for the peer to finish too, or to close the connection, then
        // close ours so the peer's wait ends at once.
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            self.recv.read_to_end(MAX_MESSAGE),
        )
        .await;
        self.conn.close(0u32.into(), b"done");
        Ok(())
    }
}

/// An in-process [`PairingChannel`], for tests.
pub struct MemoryChannel {
    tx: mpsc::UnboundedSender<PairingMessage>,
    rx: mpsc::UnboundedReceiver<PairingMessage>,
}

impl MemoryChannel {
    /// Creates two connected ends.
    #[must_use]
    pub fn pair() -> (Self, Self) {
        let (a_tx, b_rx) = mpsc::unbounded_channel();
        let (b_tx, a_rx) = mpsc::unbounded_channel();
        (Self { tx: a_tx, rx: a_rx }, Self { tx: b_tx, rx: b_rx })
    }
}

#[async_trait]
impl PairingChannel for MemoryChannel {
    async fn send(&mut self, msg: &PairingMessage) -> Result<()> {
        self.tx
            .send(msg.clone())
            .map_err(|e| Error::port("memory channel", e))
    }

    async fn recv(&mut self) -> Result<PairingMessage> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| Error::port("memory channel", "closed"))
    }
}
