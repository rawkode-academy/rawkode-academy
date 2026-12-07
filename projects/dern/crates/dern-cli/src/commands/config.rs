//! `dern pull`, `dern push` and `dern types`: the config working copy.

use std::path::Path;

use anyhow::Result;
use dern_cue::{PullOutcome, PushOutcome, core_types};

use crate::context::Ctx;

/// Prints what a pull did.
pub fn report_pull(outcomes: &[PullOutcome]) {
    for o in outcomes {
        match o {
            PullOutcome::Created(d) => println!("  new        {d}/"),
            PullOutcome::Updated(d) => println!("  updated    {d}/"),
            PullOutcome::Unchanged(d) => println!("  unchanged  {d}/"),
            PullOutcome::KeptLocal(d) => {
                println!("  local      {d}/  (edited; `dern push` to publish)");
            }
            PullOutcome::Conflict(d) => {
                println!("  conflict   {d}/  (edited here and remotely; push, or pull --force)");
            }
            PullOutcome::Failed(v, why) => eprintln!("  failed     {v}: {why}"),
        }
    }
}

/// Fetches vault config into the working copy.
pub async fn pull(ctx: &Ctx, dir: Option<&Path>, force: bool) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let ws = ctx.workspace(dir)?;
    let outcomes = ws.pull(&engine, force).await?;
    report_pull(&outcomes);
    let conflicts = outcomes
        .iter()
        .any(|o| matches!(o, PullOutcome::Conflict(_)));
    Ok(i32::from(conflicts))
}

/// Publishes edited vault config.
pub async fn push(ctx: &Ctx, dir: Option<&Path>) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let ws = ctx.workspace(dir)?;
    let mut failed = false;
    for o in ws.push(&engine).await? {
        match o {
            PushOutcome::Pushed(d, v) => println!("  pushed     {d}/  (v{v})"),
            PushOutcome::Unchanged(d) => println!("  unchanged  {d}/"),
            PushOutcome::Failed(d, why) => {
                failed = true;
                eprintln!("  refused    {d}/: {why}");
            }
        }
    }
    Ok(i32::from(failed))
}

/// Lists the core types.
#[allow(clippy::unnecessary_wraps)] // every command returns a Result
pub fn types() -> Result<i32> {
    for name in core_types::names() {
        println!("#{name}");
    }
    Ok(0)
}
