//! Releases for Tartan: a version, its notes and its Git tag, for a repository or one of its
//! projects. The tag is what counts: the host creates it when a draft is published, and a tag
//! pushed by hand can create a release when policy permits it.

mod model;
mod notes;
mod signatures;
mod store;
mod view;

use serde::Deserialize;
use tartan_ext::serde_json::{Value, json};
use tartan_ext::{Error, Event, Extension, Json, SlotContext, export, may, parse_json, ui};

use model::{Asset, Release, State};
use store::decode;

struct Releases;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdraw {
    version: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attach {
    version: String,
    #[serde(default)]
    kind: tartan_release_statement::Kind,
    name: String,
    url: String,
    digest: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Detach {
    version: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sign {
    version: String,
    signature: String,
}

fn mutate(op: &str, args: Value, ctx: &SlotContext) -> Result<Release, Error> {
    let named = |args| decode::<Named>(args).map(|named| named.version);
    match op {
        "draft" => store::draft(decode(args)?, ctx),
        "edit" => store::edit(decode(args)?, ctx),
        "write_notes" => store::write_notes(&named(args)?, ctx),
        "update" => store::update(&named(args)?, ctx),
        "sign" => {
            let Sign { version, signature } = decode(args)?;
            store::sign(&version, signature, ctx)
        }
        "clear_signatures" => store::change(
            &named(args)?,
            "signatures_cleared",
            Value::Null,
            ctx,
            |release| {
                release.drafted("cleared of signatures")?;
                release.approvals = None;
                Ok(())
            },
        ),
        "publish" => store::publish(decode(args)?, ctx),
        "discard" => store::discard(&named(args)?, ctx),
        "withdraw" => {
            let Withdraw { version, reason } = decode(args)?;
            let detail = json!({"reason": reason.trim()});
            store::change(&version, "withdrawn", detail, ctx, |release| {
                release.withdraw(&reason)
            })
        }
        "restore" => store::change(&named(args)?, "restored", Value::Null, ctx, |release| {
            signatures::authorize(release)?;
            release.restore()
        }),
        "attach" => {
            let input: Attach = decode(args)?;
            let asset = Asset {
                kind: input.kind,
                name: input.name,
                url: input.url,
                digest: input.digest,
            };
            store::attach(&input.version, asset, ctx)
        }
        "detach" => {
            let Detach { version, name } = decode(args)?;
            let detail = json!({"name": name});
            store::change(&version, "detached", detail, ctx, |release| {
                release.detach(&name)
            })
        }
        _ => Err(Error::not_found(format!("action {op}"))),
    }
}

fn unreleased(ctx: &SlotContext) -> Result<Value, Error> {
    // Reading commits costs more than a visitor may ask for.
    if !may(ctx, "publish") {
        return Err(Error::denied("releases.publish required"));
    }
    let unreleased = store::unreleased(&store::place())?;
    let commits: Vec<_> = unreleased
        .list
        .commits
        .iter()
        .map(|commit| {
            json!({
                "id": commit.id,
                "author": commit.author,
                "time": commit.time_ms,
                "subject": commit.message.lines().next().unwrap_or_default(),
            })
        })
        .collect();
    Ok(json!({
        "since": unreleased.since,
        "head": unreleased.head,
        "next": unreleased.next.to_string(),
        "commits": commits,
        "truncated": unreleased.list.truncated,
    }))
}

impl Extension for Releases {
    fn on_event(event: Event) -> Result<(), Error> {
        store::on_event(&event)
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        let input = parse_json(&args)?;
        let response = match name.as_str() {
            "list" => {
                let latest = store::latest()?.map(|release| release.version);
                let (releases, next) = store::list(&decode(input)?)?;
                let releases: Vec<_> = releases
                    .iter()
                    .map(|release| view::listed(release, latest.as_deref()))
                    .collect();
                json!({"releases": releases, "before": next})
            }
            "statement" => {
                let release = store::read(&decode::<Named>(input)?.version)?;
                json!(signatures::proof(&release)?)
            }
            "get" => {
                let release = store::read(&decode::<Named>(input)?.version)?;
                let history = store::history(&release.version)?;
                json!({"release": release, "history": history})
            }
            "latest" => json!({"release": store::latest()?}),
            "unreleased" => unreleased(&ctx)?,
            op => json!({"release": mutate(op, input, &ctx)?}),
        };
        Ok(response.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, props: Json) -> Result<Json, Error> {
        view::render(&renderer, &ctx, &parse_json(&props)?)
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        let release = mutate(&action, parse_json(&payload)?, &ctx)?;
        let version = &release.version;
        let result = match action.as_str() {
            // From a page of their own, or from one that no longer has a release to show.
            "draft" | "attach" | "withdraw" => ui::result::navigate(version),
            "discard" => ui::result::navigate("."),
            _ => {
                let text = match release.state {
                    State::Publishing => format!("Publishing {version}"),
                    _ => format!("{version} updated"),
                };
                ui::result::toast(ui::Tone::Success, &text)
            }
        };
        Ok(ui::result::and(
            result,
            ui::result::invalidate(&["releases", "release", "latest-release"]),
        )
        .to_string())
    }
}

export!(Releases);
