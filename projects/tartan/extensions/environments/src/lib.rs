//! Environments for Tartan: a cuenv pipeline that names an `environment` starts only when the
//! repository's `tartan.cue` lets its branch use it, and a person approved it if they have to. The
//! forge asks before it starts such a run, and puts the environment in the run's identity, so a
//! service that trusts "production" trusts these rules.

mod model;
mod store;
mod view;

use serde::Deserialize;
use tartan_ext::gate::Decision;
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{
    ActorKind, Error, Event, Extension, GateDecision, Json, SlotContext, context, export, may,
    parse_json,
};

use model::Answer;

struct Environments;

const TAB: &str = "environments";

/// Whether the caller may decide about runs that wait: a person, since a token that could approve
/// its own work would make the approval worth nothing.
fn may_approve(ctx: &SlotContext) -> bool {
    may(ctx, "approve")
        && ctx
            .viewer
            .as_ref()
            .is_some_and(|viewer| viewer.kind == ActorKind::User)
}

fn decode<T: serde::de::DeserializeOwned>(input: &str) -> Result<T, Error> {
    serde_json::from_value(parse_json(input)?).map_err(|e| Error::invalid(e.to_string()))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decided {
    attempt: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    environment: Option<String>,
    limit: Option<i64>,
}

fn list(args: &ListArgs) -> Result<Value, Error> {
    let environments = model::configured(&tartan_ext::host::config()).map_err(Error::invalid)?;
    let limit = args.limit.unwrap_or(30).clamp(1, 100);
    let environment = args.environment.as_deref();
    let runs = store::newest(environment, limit)?;
    let live = match environment {
        Some(name) => store::live(name)?,
        None => Vec::new(),
    };
    Ok(json!({
        "environments": environments,
        "live": live.iter().map(store::Listed::json).collect::<Vec<_>>(),
        "runs": runs.iter().map(store::Listed::json).collect::<Vec<_>>(),
    }))
}

impl Extension for Environments {
    fn on_event(event: Event) -> Result<(), Error> {
        store::on_event(&event)
    }

    fn gate(point: String, input: Json, _ctx: SlotContext) -> Result<GateDecision, Error> {
        if point != "ci.start" {
            return Err(Error::not_found(format!("gate {point}")));
        }
        Ok(match store::gate(&input)? {
            Answer::Start(clearance) => Decision::allow("")
                .hosts(clearance.hosts)
                .release_tags(clearance.tags),
            Answer::Wait(reason) => Decision::advise(reason),
            Answer::Never(reason) => Decision::veto(reason),
        }
        .build())
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        if name != "list" {
            return Err(Error::not_found(format!("tool {name}")));
        }
        // Like builds, these are for the people who work on the repository.
        if !may(&ctx, "builds.read") {
            return Err(Error::denied("builds.read required"));
        }
        Ok(list(&decode(&args)?)?.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        if renderer != TAB {
            return Err(Error::not_found(format!("renderer {renderer}")));
        }
        Ok(ui::doc_refreshing(view::tab(&ctx)?, &["ci.run.updated", store::DECIDED]).to_string())
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        let approved = match action.as_str() {
            "approve" => true,
            "reject" => false,
            _ => return Err(Error::not_found(format!("action {action}"))),
        };
        if !may_approve(&ctx) {
            return Err(Error::denied("only a person with approve may decide this"));
        }
        let (account, _) = context::attribution(ctx.viewer.as_ref())?;
        let attempt = store::decide(&decode::<Decided>(&payload)?.attempt, approved, account)?;
        let name = format!("{} / {}", attempt.project, attempt.pipeline);
        let (tone, text) = if approved {
            (Tone::Success, format!("{name} starts within half a minute"))
        } else {
            (Tone::Muted, format!("{name} is cancelled"))
        };
        Ok(ui::result::and(
            ui::result::toast(tone, &text),
            ui::result::invalidate(&["environments-tab"]),
        )
        .to_string())
    }
}

export!(Environments);
