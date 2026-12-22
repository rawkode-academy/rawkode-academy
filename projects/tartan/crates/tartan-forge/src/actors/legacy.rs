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
use crate::actors::{CallerSpan, trace_actor_rpc};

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
    crate::sql::run_tx(ctx.sql(), "legacy_seed", move |tx| async move {
        for statement in &statements {
            tx.execute(statement, None).await?;
        }
        Ok(())
    })
    .await
}

impl Handler<LegacySeed> for Forge {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "forge", LegacySeed::NAME, async move {
            seed(&ctx, action.statements).await
        })
        .await
    }
}

impl Handler<LegacySeed> for Group {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "group", LegacySeed::NAME, async move {
            seed(&ctx, action.statements).await
        })
        .await
    }
}

impl Handler<LegacySeed> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", LegacySeed::NAME, async move {
            seed(&ctx, action.statements).await
        })
        .await
    }
}

impl Handler<LegacySeed> for Subscriber {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: LegacySeed) -> Result<()> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "subscriber", LegacySeed::NAME, async move {
            seed(&ctx, action.statements).await
        })
        .await
    }
}
