//! `tartan.fixture`: a test extension for the host's event delivery.
//!
//! - `on-event` records each event it receives in its `seen` table and emits `seen` with the
//!   event's sequence number; an update of `refs/heads/fail` makes it fail instead.
//! - the `seen` tool returns what it has recorded, oldest first.
//! - the `call` tool calls `{extension, repo, tool, args}` through the host, as its manifest's
//!   `permissions.calls` allows, and returns `{result}` or the host's error.
//! - the `ci.select` gate, which only tests list in the manifest, answers for each run as its
//!   branch is named: `nothing`, `machine`, `watch` (evidence and no answer), `fail` and `slow`
//!   (`nothing`, but later than the forge waits). It says nothing about any other branch.
//! - UI with no web change (spec: extension-contributions): the page `home` (route `:tab?`,
//!   opened by the `repo.tab` contribution `fixture`, badge `seen`), the `entity.panel:issue`
//!   contribution `issue-panel`, the admin-only `settings.repo` contribution `settings`, and the
//!   command `ping` running the action `ping`. Each render shows the context the host gave it.

#[allow(unsafe_code)]
mod bindings {
    wit_bindgen::generate!({
        path: "../../wit",
        world: "extension",
    });

    use super::Fixture;
    export!(Fixture);
}

use bindings::{Error, Event, GateDecision, Guest, SlotContext};
use serde_json::{Value, json};

use crate::bindings::tartan::ext::sql::{self, Value as SqlValue};
use crate::bindings::tartan::ext::types::Verdict;
use crate::bindings::tartan::ext::{calls, effects, host};

struct Fixture;

impl Guest for Fixture {
    fn init() -> Result<(), Error> {
        Ok(())
    }

    fn on_event(event: Event) -> Result<(), Error> {
        let data: Value =
            serde_json::from_str(&event.data).map_err(|error| Error::Invalid(error.to_string()))?;
        if data["ref_name"] == "refs/heads/fail" {
            return Err(Error::Internal("refs/heads/fail always fails".to_owned()));
        }
        if data["ref_name"] == "refs/heads/timer" {
            effects::set_timer(
                "inbox",
                bindings::tartan::ext::host::now_ms().saturating_add(500),
            );
        }
        let seq = i64::try_from(event.seq).map_err(|error| Error::Invalid(error.to_string()))?;
        sql::exec(
            "INSERT OR IGNORE INTO seen (source, seq, type) VALUES (?, ?, ?)",
            &[
                SqlValue::Text(event.source.clone()),
                SqlValue::Integer(seq),
                SqlValue::Text(event.kind.clone()),
            ],
        )?;
        let payload = json!({ "source": event.source, "seq": event.seq, "type": event.kind });
        effects::emit("seen", None, &payload.to_string())
    }

    fn on_timer(key: String) -> Result<(), Error> {
        sql::exec(
            "INSERT INTO seen (source, seq, type) SELECT 'timer', COUNT(*) + 1, ? FROM seen WHERE source = 'timer'",
            &[SqlValue::Text(key)],
        )?;
        Ok(())
    }

    fn gate(point: String, input: String, _ctx: SlotContext) -> Result<GateDecision, Error> {
        let annotations = match point.as_str() {
            "ci.select" => json!({ "runs": select(&input)? }),
            _ => json!([]),
        };
        Ok(GateDecision {
            verdict: Verdict::Allow,
            message: String::new(),
            annotations: annotations.to_string(),
            full_scan: false,
        })
    }

    fn echo(_event: Event, _input: String) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }

    fn render(renderer: String, ctx: SlotContext, props: String) -> Result<String, Error> {
        let props: Value =
            serde_json::from_str(&props).map_err(|error| Error::Invalid(error.to_string()))?;
        let title = match renderer.as_str() {
            "home" => "Fixture",
            "panel" => "Fixture panel",
            "file" => "Fixture file view",
            "decorator" => "Fixture decorator",
            "change" => "Fixture change panel",
            "settings" => "Fixture settings",
            _ => return Err(Error::NotFound(format!("renderer {renderer}"))),
        };
        let mut children = vec![
            json!({ "t": "heading", "text": title, "level": 2 }),
            json!({ "t": "kv", "items": context_items(&renderer, &ctx, &props) }),
        ];
        if renderer == "home" && ctx.rights.iter().any(|right| right == "write") {
            children.push(json!({
                "t": "button",
                "text": "Ping",
                "action": { "id": "ping", "payload": { "note": "from the page" } },
            }));
        }
        Ok(json!({ "v": 2, "root": { "t": "stack", "children": children } }).to_string())
    }

    fn badges(_ctx: SlotContext) -> Result<String, Error> {
        let rows = sql::exec("SELECT count(*) FROM seen", &[])?;
        let seen = match rows.values.first().and_then(|row| row.first()) {
            Some(SqlValue::Integer(count)) => *count,
            _ => 0,
        };
        Ok(json!({ "seen": seen }).to_string())
    }

    fn on_action(action: String, payload: String, ctx: SlotContext) -> Result<String, Error> {
        if action != "ping" {
            return Err(Error::NotFound(format!("action {action}")));
        }
        let payload: Value =
            serde_json::from_str(&payload).map_err(|error| Error::Invalid(error.to_string()))?;
        let note = payload["note"].as_str().unwrap_or("pong");
        let from = ctx.contribution.unwrap_or_else(|| "a command".to_owned());
        Ok(json!({
            "v": 2,
            "toast": { "tone": "info", "text": format!("{note} ({from})") },
            "invalidate": ["home"],
        })
        .to_string())
    }

    fn call_tool(name: String, args: String, _ctx: SlotContext) -> Result<String, Error> {
        if name == "arm" {
            let args: Value =
                serde_json::from_str(&args).map_err(|error| Error::Invalid(error.to_string()))?;
            let delay = args["delay"]
                .as_u64()
                .ok_or_else(|| Error::Invalid("expected a delay".into()))?;
            let now = bindings::tartan::ext::host::now_ms();
            sql::exec(
                "INSERT INTO seen (source, seq, type) SELECT 'tool', COUNT(*) + 1, 'arm' FROM seen WHERE source = 'tool'",
                &[],
            )?;
            effects::emit("seen", None, &json!({"type": "armed"}).to_string())?;
            effects::set_timer("rollup", now.saturating_add(delay));
            return Ok("{}".into());
        }
        if name == "call" {
            let args: Value =
                serde_json::from_str(&args).map_err(|error| Error::Invalid(error.to_string()))?;
            let text = |key: &str| args[key].as_str().unwrap_or_default().to_owned();
            let result = calls::call(
                &text("extension"),
                args["repo"].as_str(),
                &text("tool"),
                &args["args"].to_string(),
            )?;
            let result: Value = serde_json::from_str(&result).unwrap_or(Value::String(result));
            return Ok(json!({ "result": result }).to_string());
        }
        if name != "seen" {
            return Err(Error::NotFound(format!("tool {name}")));
        }
        let rows = sql::exec(
            "SELECT source, seq, type FROM seen ORDER BY source, seq",
            &[],
        )?;
        let seen: Vec<Value> = rows
            .values
            .iter()
            .map(|row| match row.as_slice() {
                [
                    SqlValue::Text(source),
                    SqlValue::Integer(seq),
                    SqlValue::Text(kind),
                ] => {
                    json!({ "source": source, "seq": seq, "type": kind })
                }
                _ => Value::Null,
            })
            .collect();
        Ok(json!({ "seen": seen }).to_string())
    }

    fn provide_context(_request: String) -> Result<String, Error> {
        Ok("{}".to_owned())
    }
}

/// The context a render got, as key/value items, for tests to read back.
fn context_items(renderer: &str, ctx: &SlotContext, props: &Value) -> Vec<Value> {
    let route: serde_json::Map<String, Value> = ctx
        .route
        .iter()
        .map(|(key, value)| (key.clone(), json!(value)))
        .collect();
    let entity = ctx
        .entity
        .as_ref()
        .map(|entity| format!("{}:{}", entity.kind, entity.id));
    let item = |key: &str, value: Value| json!({ "k": key, "v": value });
    vec![
        item("renderer", json!(renderer)),
        item("slot", json!(ctx.slot)),
        item("contribution", json!(ctx.contribution)),
        item("route", json!(Value::Object(route).to_string())),
        item("ref", json!(ctx.git_ref)),
        item("path", json!(ctx.path)),
        item("entity", json!(entity)),
        item("rights", json!(ctx.rights.join(","))),
        item("props", json!(props.to_string())),
    ]
}

/// How long the forge waits for `ci.select`, and some more.
const TOO_LONG_MS: u64 = 12_000;

/// What the fixture says about the runs of a push, by their ids.
fn select(input: &str) -> Result<Value, Error> {
    let input: Value =
        serde_json::from_str(input).map_err(|error| Error::Invalid(error.to_string()))?;
    let mut said = serde_json::Map::new();
    for run in input["runs"].as_array().into_iter().flatten() {
        let branch = run["ref"].as_str().unwrap_or_default();
        let answer = match branch.trim_start_matches("refs/heads/") {
            "nothing" => json!("nothing_to_do"),
            "machine" => json!("machine"),
            "watch" => Value::Null,
            "fail" => return Err(Error::Internal("refs/heads/fail always fails".to_owned())),
            "slow" => {
                let until = host::now_ms() + TOO_LONG_MS;
                while host::now_ms() < until {}
                json!("nothing_to_do")
            }
            _ => continue,
        };
        let need = json!({ "answer": answer, "message": "the fixture says so", "evidence": run });
        said.insert(run["run_id"].as_str().unwrap_or_default().to_owned(), need);
    }
    Ok(Value::Object(said))
}
