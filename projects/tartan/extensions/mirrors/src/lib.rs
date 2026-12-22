//! Mirrors for Tartan: copies a repository's branches and tags to the Git hosts its `tartan.cue`
//! names, after every push. The host keeps the deploy keys and runs the pushes; this decides
//! when, remembers what each mirror confirmed and shows how it fares.

mod model;
mod store;
mod view;

use serde::Deserialize;
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, Event, Extension, Json, SlotContext, export, git, has_right, parse_json};

struct Mirrors;

/// The contribution that shows the mirrors.
const SETTINGS: &str = "mirrors";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    mirror: String,
}

fn named(payload: &str) -> Result<String, Error> {
    serde_json::from_value::<Named>(parse_json(payload)?)
        .map(|named| named.mirror)
        .map_err(|e| Error::invalid(e.to_string()))
}

impl Extension for Mirrors {
    fn init() -> Result<(), Error> {
        store::push_all()
    }

    fn on_event(event: Event) -> Result<(), Error> {
        store::on_event(&event)
    }

    fn on_timer(_key: String) -> Result<(), Error> {
        store::push_all()
    }

    fn call_tool(name: String, _args: Json, ctx: SlotContext) -> Result<Json, Error> {
        if name != "status" {
            return Err(Error::not_found(format!("tool {name}")));
        }
        // What a mirror prints when it refuses a push is not for every reader.
        if !has_right(&ctx, "write") {
            return Err(Error::denied("write access required"));
        }
        let mirrors = store::list()?
            .iter()
            .map(view::status)
            .collect::<Result<Vec<Value>, _>>()?;
        Ok(json!({"mirrors": mirrors}).to_string())
    }

    fn render(renderer: String, _ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        if renderer != SETTINGS {
            return Err(Error::not_found(format!("renderer {renderer}")));
        }
        Ok(ui::doc_refreshing(view::settings()?, &["mirror.updated"]).to_string())
    }

    fn on_action(action: String, payload: Json, _ctx: SlotContext) -> Result<Json, Error> {
        let name = named(&payload)?;
        let mirror = store::mirror(&name)?;
        let text = match action.as_str() {
            "create_key" => {
                git::make_deploy_key(&name)?;
                format!("Add the key to {name} with write access")
            }
            "push" => {
                store::push(&name, &mirror)?;
                format!("Pushing to {name}")
            }
            _ => return Err(Error::not_found(format!("action {action}"))),
        };
        Ok(ui::result::and(
            ui::result::toast(Tone::Success, &text),
            ui::result::invalidate(&[SETTINGS]),
        )
        .to_string())
    }
}

export!(Mirrors);
