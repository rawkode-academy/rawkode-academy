//! Fresh verification of a public signed statement, shared by the forge and
//! independent clients. No Git cache, private tokens, or caller-provided PDS URLs.

use crate::handle::HandleVerdict;
use crate::proof::{
    RecordAnswer, RecordRef, SignatureJudgement, fetch_record, judge_in_namespace, prove_record,
};
use crate::resolver::VerifyingResolver;
use crate::signature::COLLECTION;
use crate::signature::block::SignatureBlock;
use crate::signature::record::NAMESPACE_GIT;

/// Identity at verification time. Only the DID counts towards a signing policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    /// The identity proved by the repository commit.
    pub did: String,
    /// A handle verified in both directions, when available.
    pub handle: Option<String>,
}

/// Results are deliberately bounded and contain neither record bytes nor network errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StatementError {
    /// Malformed input, missing record, or proof of a different statement.
    #[error("the signer has no matching signed statement")]
    Invalid,
    /// A transient failure should not be mistaken for a good signature.
    #[error("the signer's identity or record proof is unavailable")]
    Unavailable,
}

/// Verify an exact, non-Git statement against the signer's current public repository.
/// The expected namespace is supplied by the application, never inferred from a record.
pub async fn verify(
    resolver: &VerifyingResolver,
    namespace: &str,
    payload: &[u8],
    signature: &str,
    now_ms: u64,
) -> Result<Signer, StatementError> {
    use StatementError::{Invalid, Unavailable};

    if namespace == NAMESPACE_GIT
        || namespace.is_empty()
        || namespace.len() > 64
        || !namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
    {
        return Err(Invalid);
    }
    let block =
        SignatureBlock::parse(signature.as_bytes(), resolver.mode()).map_err(|_| Invalid)?;
    let resolved = resolver.resolve_did(&block.did).await.map_err(|error| {
        if error.is_transient() {
            Unavailable
        } else {
            Invalid
        }
    })?;
    let identity = resolved.identity.ok_or(Invalid)?;
    let key = identity.signing_key.clone().ok_or(Invalid)?;
    let pds = identity.pds.as_deref().ok_or(Invalid)?;
    let reference = RecordRef {
        did: block.did.clone(),
        collection: COLLECTION.into(),
        rkey: block.rkey.as_str().into(),
    };
    let car = match fetch_record(resolver.fetch(), pds, &reference).await {
        RecordAnswer::Car(bytes) => bytes,
        RecordAnswer::RecordNotFound => return Err(Invalid),
        RecordAnswer::RepoUnavailable(_)
        | RecordAnswer::Unavailable(_)
        | RecordAnswer::Failed(_) => return Err(Unavailable),
    };
    let proof = prove_record(car, reference, key, now_ms).await;
    match judge_in_namespace(proof, &block, namespace, payload) {
        SignatureJudgement::Verified { .. } => (),
        SignatureJudgement::Incomplete(_) | SignatureJudgement::Invalid(_) => {
            return Err(Unavailable);
        }
        SignatureJudgement::Mismatch(_)
        | SignatureJudgement::Replaced { .. }
        | SignatureJudgement::Absent { .. } => return Err(Invalid),
    }
    let handle = match resolver.verify_handle(&identity).await {
        HandleVerdict::Verified(handle) => Some(handle.as_str().into()),
        _ => None,
    };
    Ok(Signer {
        did: block.did.as_str().into(),
        handle,
    })
}
