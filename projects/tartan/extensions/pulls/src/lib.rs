//! Pull requests for Tartan: propose a branch, follow its pushes and land it. The host moves
//! the branches; this extension decides when, how and for whom.

mod checks;
mod model;
mod store;
mod view;

use serde::Deserialize;
use tartan_ext::gate::Decision;
use tartan_ext::serde_json::{Value, json};
use tartan_ext::{
    Error, Event, Extension, GateDecision, Json, SlotContext, export, has_right, may, parse_json,
    ui,
};

use model::{Pull, State};
use store::decode;

struct Pulls;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Number {
    number: u32,
}

fn mutate(op: &str, args: Value, ctx: &SlotContext) -> Result<Pull, Error> {
    match op {
        "open" => store::open(decode(args)?, ctx).map(|(pull, _)| pull),
        "edit" => store::edit(decode(args)?, ctx),
        "merge" => store::merge(decode(args)?, ctx),
        "update" => store::update(decode::<Number>(args)?.number, ctx),
        "approve" => store::approve(&decode(args)?, ctx),
        "ready" | "draft" | "close" | "reopen" => {
            store::step(op, decode::<Number>(args)?.number, ctx)
        }
        _ => Err(Error::not_found(format!("action {op}"))),
    }
}

impl Extension for Pulls {
    fn on_event(event: Event) -> Result<(), Error> {
        store::on_event(&event)
    }

    fn on_timer(key: String) -> Result<(), Error> {
        store::on_timer(&key)
    }

    fn gate(point: String, input: Json, ctx: SlotContext) -> Result<GateDecision, Error> {
        if point != "ref.update" {
            return Err(Error::not_found(format!("gate {point}")));
        }
        let refusal = store::settings().refusal(&input, has_right(&ctx, "admin"))?;
        Ok(match refusal {
            Some(message) => Decision::veto(message),
            None => Decision::allow(""),
        }
        .build())
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        let input = parse_json(&args)?;
        let response = match name.as_str() {
            "list" => {
                let (pulls, next) = store::list(&decode(input)?)?;
                json!({"pulls": pulls.iter().map(view::listed).collect::<Vec<_>>(), "before": next})
            }
            "get" => {
                let number = decode::<Number>(input)?.number;
                let pull = store::read(number)?;
                let mut found = json!({"pull": pull, "history": store::history(number)?});
                // Builds are for those who may see them, and so is their outcome.
                if may(&ctx, "builds.read") {
                    found["checks"] = json!(checks::of(&pull, &store::settings())?);
                }
                found
            }
            "open" if store::agent_notes(&ctx) => {
                let (pull, created) = store::open(decode(input)?, &ctx)?;
                json!({"pull":pull,"created":created})
            }
            op => json!({"pull": mutate(op, input, &ctx)?}),
        };
        Ok(response.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        view::render(&renderer, &ctx)
    }

    fn badges(_ctx: SlotContext) -> Result<Json, Error> {
        Ok(json!({"open": store::open_count()?}).to_string())
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        let pull = mutate(&action, parse_json(&payload)?, &ctx)?;
        let result = if action == "open" {
            ui::result::navigate(&pull.number.to_string())
        } else {
            let text = match pull.state {
                _ if action == "update" => format!("Fetching #{}", pull.number),
                _ if action == "approve" => format!("CI may run for #{}", pull.number),
                State::Merging => format!("Landing #{}", pull.number),
                State::Draft => format!("#{} is a draft", pull.number),
                State::Closed => format!("#{} closed", pull.number),
                _ => format!("#{} updated", pull.number),
            };
            ui::result::toast(ui::Tone::Success, &text)
        };
        Ok(ui::result::and(
            result,
            ui::result::invalidate(&["pulls", "pull", "change-pulls"]),
        )
        .to_string())
    }
}

export!(Pulls);
