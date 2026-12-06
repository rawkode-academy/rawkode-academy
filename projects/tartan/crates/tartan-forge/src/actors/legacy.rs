//! Test support for the org migration (design, *Testing the migration*): an org-based forge
//! cannot be built once orgs are gone, so tests seed one by running the old schemas' SQL in the
//! forge, org, repository and subscriber actors. Compiled only with the `legacy-org-seed` feature, never in
//! release builds.

use std::sync::Arc;

use anyhow::Result;
use rivetkit::Handler;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};

use crate::actors::forge::Forge;
use crate::actors::group::Group;
use crate::actors::repo::Repo;
use crate::actors::subscriber::Subscriber;

/// Runs SQL statements in the actor's database, in order, in one transaction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LegacySeed {
    /// The statements.
    pub statements: Vec<String>,
}

impl Action for LegacySeed {
    type Output = ();

    const NAME: &'static str = "legacySeed";
}

async fn seed<A: Actor>(ctx: &Ctx<A>, statements: Vec<String>) -> Result<()> {
    ctx.sql()
        .transaction(
            move |tx| async move {
                for statement in &statements {
                    tx.execute(statement, None).await?;
                }
                Ok(())
            },
            SqliteTransactionOptions {
                name: Some("legacy_seed"),
                timeout: None,
            },
        )
        .await
}

impl Handler<LegacySeed> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        seed(&ctx, action.statements).await
    }
}

impl Handler<LegacySeed> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        seed(&ctx, action.statements).await
    }
}

impl Handler<LegacySeed> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        seed(&ctx, action.statements).await
    }
}

impl Handler<LegacySeed> for Subscriber {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        seed(&ctx, action.statements).await
    }
}
