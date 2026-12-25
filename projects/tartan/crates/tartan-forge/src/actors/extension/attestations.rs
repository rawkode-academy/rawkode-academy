//! The only bridge between the guest's statement capability and the forge's
//! public AT Protocol resolver. Signer authorization belongs to the guest.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::future::try_join_all;
use tartan_atproto::signature::statement::{self, StatementError};
use tartan_extensions::{
    ExtensionError, Permissions, StatementPermission, StatementSigner, StatementVerifier,
};

use crate::services::services;

pub(super) fn allowed(permissions: &Permissions) -> Option<Arc<dyn StatementVerifier>> {
    permissions
        .statements
        .contains(&StatementPermission::Verify)
        .then(|| Arc::new(PublicStatements) as Arc<dyn StatementVerifier>)
}

struct PublicStatements;

#[async_trait]
impl StatementVerifier for PublicStatements {
    async fn verify(
        &self,
        namespace: &str,
        payload: &[u8],
        signatures: &[String],
    ) -> Result<Vec<StatementSigner>, ExtensionError> {
        let services =
            services().map_err(|_| ExtensionError::Unavailable("identity service".into()))?;
        let now_ms = services
            .clock
            .now_ms()
            .try_into()
            .map_err(|_| ExtensionError::Unavailable("invalid clock".into()))?;
        let checks = signatures.iter().map(|block| async move {
            let signer =
                statement::verify(&services.resolver, namespace, payload, block, now_ms).await?;
            Ok(StatementSigner {
                did: signer.did,
                handle: signer.handle,
            })
        });
        let results = tokio::time::timeout(Duration::from_secs(8), try_join_all(checks))
            .await
            .unwrap_or(Err(StatementError::Unavailable));
        results.map_err(|error| match error {
            StatementError::Invalid => ExtensionError::Invalid(error.to_string()),
            StatementError::Unavailable => ExtensionError::Unavailable(error.to_string()),
        })
    }
}
