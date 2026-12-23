//! The `gate` export: whether the extension lets refs move.

use super::*;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::ref_gates::{GateRefs, GateReply};
use tartan_extensions::{GatePoint, Verdict};

impl Handler<GateRefs> for Extension {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: GateRefs) -> Result<GateReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "extension", GateRefs::NAME, async move {
            self.keep_up(&ctx, action.plan.as_ref()).await?;
            let _call = self.calls.read().await;
            let (spec, loaded) = self.installed(&ctx).await?;
            let point = GatePoint::RefUpdate;
            if !loaded.package.manifest.gates.contains(&point) {
                return Ok(GateReply::Allow);
            }
            let mut context = slot_context(&spec, &action.viewer);
            grant(
                &mut context,
                &Held::new(&action.rights, &loaded.package.manifest),
            );
            let mut env =
                self.environment(&spec, &loaded, CallEntry::Gate, self.read_only_sql(&ctx));
            env.git = self.git(&ctx, &spec, &loaded, None);
            let input = json!({"changes": action.changes, "via": action.via}).to_string();
            let decision = loaded
                .component
                .gate(env, point.as_str(), &input, &context)
                .await?
                .result
                .map_err(|error| anyhow!("the gate failed: {error:?}"))?;
            Ok(match decision.verdict {
                Verdict::Allow | Verdict::Advise => GateReply::Allow,
                Verdict::Veto => GateReply::Veto(one_line(&decision.message)),
            })
        })
        .await
    }
}

/// A Git client shows the reason on one line.
fn one_line(message: &str) -> String {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let line: String = line.chars().filter(|c| !c.is_control()).take(300).collect();
    if line.is_empty() {
        "refused".to_owned()
    } else {
        line
    }
}
