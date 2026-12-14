//! Delivery follows Issues and Reviews, keeping plans, claims and CI evidence in one scope.

mod model;
mod store;
mod view;

use serde::Deserialize;
use tartan_ext::serde_json::json;
use tartan_ext::{Error, Event, Extension, Json, SlotContext, export, parse_json, ui};

struct Delivery;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Detail {
    number: u32,
    before: Option<u32>,
}

impl Extension for Delivery {
    fn on_event(event: Event) -> Result<(), Error> {
        store::event(event)
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        let input = parse_json(&args)?;
        let result = match name.as_str() {
            "summary" => store::summary()?,
            "list" => {
                let (rows, next) = store::queue(store::decode(input)?, &ctx)?;
                json!({"work":rows, "before":next})
            }
            "get" => {
                let detail: Detail = store::decode(input)?;
                let work = store::read(detail.number)?;
                let reviews = store::reviews(detail.number)?;
                let history = store::history(detail.number, detail.before)?;
                let before = history
                    .last()
                    .and_then(|e| e["version"].as_u64())
                    .filter(|v| *v > 1);
                json!({"work":work, "history":history, "reviews":reviews, "before":before})
            }
            op => store::mutate(op, input, &ctx)?,
        };
        Ok(result.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        view::render(&renderer, &ctx)
    }

    fn badges(_ctx: SlotContext) -> Result<Json, Error> {
        Ok(json!({"blocked":store::summary()?["blocked"]}).to_string())
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        let result = store::mutate(&action, parse_json(&payload)?, &ctx)?;
        let label = if result["changed"] == false {
            "Already recorded"
        } else {
            "Delivery updated"
        };
        Ok(ui::result::and(
            ui::result::toast(ui::Tone::Success, label),
            ui::result::invalidate(&["delivery", "queue", "detail", "issue-delivery"]),
        )
        .to_string())
    }
}

export!(Delivery);
