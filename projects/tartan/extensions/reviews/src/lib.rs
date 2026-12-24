//! Branch reviews for Tartan. The repository log is the authority for branch tips.

mod model;
mod pulls;
mod rules;
mod store;
mod view;

use serde::Deserialize;
use tartan_ext::gate::Decision;
use tartan_ext::serde_json::{Value, json};
use tartan_ext::{
    Error, Event, Extension, GateDecision, Json, SlotContext, export, parse_json, ui,
};

use store::decode;

struct Reviews;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Get {
    #[serde(default)]
    id: String,
    pull: Option<u32>,
    before: Option<u32>,
}

fn mutate(op: &str, args: Value, ctx: &SlotContext) -> Result<model::Review, Error> {
    match op {
        "request" => store::request(decode(args)?, ctx),
        "comment" | "decide" if args["pull"].is_u64() => pulls::feedback(op, decode(args)?, ctx),
        "comment" | "decide" | "withdraw" => store::feedback(op, decode(args)?, ctx),
        _ => Err(Error::not_found("review action")),
    }
}

impl Extension for Reviews {
    fn on_event(event: Event) -> Result<(), Error> {
        store::on_event(event)
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        let input = parse_json(&args)?;
        let response = match name.as_str() {
            "list" => {
                let (reviews, next) = store::list(decode(input)?)?;
                json!({"reviews":reviews,"before":next})
            }
            "get" => {
                let request: Get = decode(input)?;
                if let Some(number) = request.pull {
                    let review = store::of_pull(number)?
                        .ok_or_else(|| Error::not_found("no review of this pull request"))?;
                    let entries = store::pull_history(number)?;
                    return Ok(json!({"review":review,"history":entries,"before":null}).to_string());
                }
                let review = store::read(&request.id)?;
                let entries = store::history(&request.id, request.before)?;
                let more = entries.last().map(|r| r.version).filter(|v| *v > 1);
                json!({"review":review,"history":entries,"before":more})
            }
            "heads" => {
                let (heads, next) = store::heads(input["before"].as_i64())?;
                json!({"heads":heads,"before":next})
            }
            "branches" => {
                json!({"branches":store::branches(input["sha"].as_str().unwrap_or_default())?})
            }
            other => json!({"review":mutate(other,input,&ctx)?}),
        };
        Ok(response.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        view::render(&renderer, &ctx)
    }

    fn badges(_ctx: SlotContext) -> Result<Json, Error> {
        Ok(json!({"pending":store::pending()?}).to_string())
    }

    fn gate(point: String, input: Json, _ctx: SlotContext) -> Result<GateDecision, Error> {
        if point != "ref.update" {
            return Err(Error::not_found(format!("gate {point}")));
        }
        Ok(match pulls::gate(&input)? {
            Some(message) => Decision::veto(message),
            None => Decision::allow(""),
        }
        .build())
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        let mut args = parse_json(&payload)?;
        if action == "request"
            && let Some(number) = args["issue"].as_str()
        {
            args["issue"] = if number.trim().is_empty() {
                Value::Null
            } else {
                json!(
                    number
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| Error::invalid("issue number required"))?
                )
            };
        }
        if action == "request" && args["reviewer"].as_str() == Some("") {
            args["reviewer"] = Value::Null;
        }
        let review = mutate(&action, args, &ctx)?;
        let result = if action == "request" {
            ui::result::navigate(&review.id)
        } else if let Some(why) = &review.not_landed {
            ui::result::toast(
                ui::Tone::Warning,
                &format!("Approved, but not landed: {why}"),
            )
        } else if review.approval.is_some() && action == "decide" {
            ui::result::toast(ui::Tone::Success, "Approved. It is landing now.")
        } else {
            ui::result::toast(ui::Tone::Success, "Review sent")
        };
        Ok(ui::result::and(
            result,
            ui::result::invalidate(&["reviews", "change-reviews", "issue-reviews", "pull-review"]),
        )
        .to_string())
    }
}

export!(Reviews);
