//! Hardware-key authorisation for CLI account operations.
use crate::context::DernEngine;
use anyhow::Result;
pub(crate) use dern_ctap::{existing, register};

pub(crate) async fn authorise(engine: &DernEngine) -> Result<dern_core::keys::AccountKeys> {
    let a = existing(&engine.identity().did)?;
    let signed = a.signed.clone();
    Ok(engine.authorise_passkey(a.proof(&signed)).await?)
}
