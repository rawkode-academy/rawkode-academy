//! Public statement verification is a capability of its own.

use async_trait::async_trait;

/// Checks current proofs without exposing a public-network client to the guest.
#[async_trait]
pub trait StatementVerifier: Send + Sync {
    /// Return the verified identities, in signature order, or reject the whole batch.
    async fn verify(
        &self,
        namespace: &str,
        payload: &[u8],
        signatures: &[String],
    ) -> Result<Vec<crate::StatementSigner>, crate::ExtensionError>;
}
