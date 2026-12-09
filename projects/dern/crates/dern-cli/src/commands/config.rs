//! `dern pull`, `dern push` and `dern types`: the config working copy.

use std::path::Path;

use anyhow::Result;
use dern_cue::{PullOutcome, PushOutcome, core_types};

use crate::context::{Ctx, print_json, sanitize_terminal};

/// Prints what a pull did.
pub fn report_pull(outcomes: &[PullOutcome]) {
    for o in outcomes {
        match o {
            PullOutcome::Created(d) => println!("  new        {}/", sanitize_terminal(d)),
            PullOutcome::Updated(d) => println!("  updated    {}/", sanitize_terminal(d)),
            PullOutcome::Unchanged(d) => println!("  unchanged  {}/", sanitize_terminal(d)),
            PullOutcome::KeptLocal(d) => {
                println!(
                    "  local      {}/  (edited; `dern push` to publish)",
                    sanitize_terminal(d)
                );
            }
            PullOutcome::Conflict(d) => {
                println!(
                    "  conflict   {}/  (edited here and remotely; push, or pull --force)",
                    sanitize_terminal(d)
                );
            }
            PullOutcome::Failed(v, why) => {
                eprintln!(
                    "  failed     {}: {}",
                    sanitize_terminal(v),
                    sanitize_terminal(why)
                );
            }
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
            PushOutcome::Pushed(d, v) => {
                println!("  pushed     {}/  (v{v})", sanitize_terminal(&d));
            }
            PushOutcome::Unchanged(d) => println!("  unchanged  {}/", sanitize_terminal(&d)),
            PushOutcome::Failed(d, why) => {
                failed = true;
                eprintln!(
                    "  refused    {}/: {}",
                    sanitize_terminal(&d),
                    sanitize_terminal(&why)
                );
            }
        }
    }
    Ok(i32::from(failed))
}

/// Lists the core types.
pub fn types(ctx: &Ctx) -> Result<i32> {
    if ctx.is_json() {
        let names: Vec<String> = core_types::names()
            .into_iter()
            .map(|n| format!("#{n}"))
            .collect();
        print_json(&serde_json::json!(names))?;
    } else {
        for name in core_types::names() {
            println!("#{name}");
        }
    }
    Ok(0)
}
