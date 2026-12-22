//! Views use the same operations as agents' tools.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, account, context, has_right, route_param};

use crate::checks::{self, Check, Verdict};
use crate::model::{Author, Pull, State, Strategy};
use crate::store::{self, Entry, Filter};

/// The extension with a page for each CI run.
const BUILDS: &str = "cuenv-build.tartan.rawkode.academy";

const TABS: [(&str, &str); 3] = [("open", "Open"), ("merged", "Merged"), ("closed", "Closed")];

fn tone(state: State) -> Tone {
    match state {
        State::Draft | State::Closed => Tone::Muted,
        State::Open => Tone::Info,
        State::Merging => Tone::Warning,
        State::Merged => Tone::Success,
    }
}

fn label(state: State) -> &'static str {
    match state {
        State::Draft => "Draft",
        State::Open => "Open",
        State::Merging => "Landing",
        State::Merged => "Merged",
        State::Closed => "Closed",
    }
}

fn person(author: &Author) -> Value {
    let who = if account::is_person(&author.account) {
        ui::person(&author.account)
    } else {
        ui::text(&author.account)
    };
    if author.agent.is_some() {
        ui::row(vec![ui::badge("Agent", Tone::Info), who])
    } else {
        who
    }
}

/// What a list row shows.
pub fn listed(pull: &Pull) -> Value {
    json!({
        "number": pull.number,
        "state": pull.state,
        "label": label(pull.state),
        "title": pull.title,
        "base": pull.base,
        "head": pull.head,
        "head_sha": pull.head_sha,
        "author": pull.author.account,
        "updated": pull.updated_ms,
    })
}

fn rows(state: &str) -> Value {
    ui::query_list(
        "list",
        json!({"state": state}),
        "pulls",
        &[
            ui::QueryColumn {
                key: "label",
                title: "State",
                kind: Some("badge"),
                tones: &[
                    ("Open", Tone::Info),
                    ("Draft", Tone::Muted),
                    ("Landing", Tone::Warning),
                    ("Merged", Tone::Success),
                    ("Closed", Tone::Muted),
                ],
                ..Default::default()
            },
            ui::QueryColumn {
                key: "title",
                title: "Title",
                place: Some("title"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "number",
                title: "Number",
                kind: Some("id"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "author",
                title: "Author",
                kind: Some("person"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "head",
                title: "Branch",
                place: Some("meta"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "updated",
                title: "Updated",
                kind: Some("date"),
                ..Default::default()
            },
        ],
        Some("{number}"),
        Some(("before", "before")),
    )
}

fn queue(ctx: &SlotContext) -> Value {
    let current = route_param(ctx, "state").unwrap_or("open");
    let tabs: Vec<_> = TABS
        .iter()
        .map(|(state, text)| ui::NavItem {
            text,
            href: if *state == "open" {
                ".".into()
            } else {
                format!("state/{state}")
            },
            icon: None,
            note: None,
            current: *state == current,
        })
        .collect();
    let mut head = vec![ui::nav("Pull requests by state", &tabs)];
    if has_right(ctx, "write") {
        head.push(ui::link_button(
            "New pull request",
            "new",
            Some("plus"),
            true,
        ));
    }
    ui::stack(vec![ui::row(head), rows(current)])
}

fn new() -> Result<Value, Error> {
    let settings = store::settings();
    let branches = store::candidates(&settings.base)?;
    if branches.is_empty() {
        return Ok(ui::empty(
            "No branch to propose",
            Some("Push a branch, then open a pull request for it."),
        ));
    }
    let options: Vec<_> = branches.iter().map(|b| (b.as_str(), b.as_str())).collect();
    Ok(ui::stack(vec![
        ui::heading("New pull request", 2),
        ui::form(
            vec![
                ui::select("head", Some("Branch"), &options, Some(options[0].0)),
                ui::input(
                    "base",
                    Some(&format!("Into (empty for {})", settings.base)),
                    false,
                ),
                ui::input("title", Some("Title"), true),
                ui::textarea("body", Some("Description, in Markdown"), false),
                ui::checkbox("draft", Some("Draft"), false),
            ],
            "Open pull request",
            ui::action("open", None, None),
        ),
    ]))
}

fn moment(entry: Entry) -> ui::Moment {
    let text = |key: &str| entry.detail[key].as_str().unwrap_or_default().to_owned();
    let short = |key: &str| text(key).chars().take(10).collect::<String>();
    let (line, tone) = match entry.action.as_str() {
        "opened" => (format!("opened this at {}", short("sha")), None),
        "pushed" => (format!("The branch moved to {}", short("to")), None),
        "edited" if entry.detail.is_null() => ("edited the description".into(), None),
        "edited" => (format!("renamed this from “{}”", text("from")), None),
        "ready" => ("marked this ready".into(), Some(Tone::Info)),
        "draft" => ("made this a draft".into(), None),
        "closed" => ("closed this".into(), Some(Tone::Muted)),
        "reopened" => ("reopened this".into(), None),
        "branch_deleted" => (
            "Closed because its branch was deleted".into(),
            Some(Tone::Muted),
        ),
        "retargeted" => (
            format!(
                "Now targets {}, since #{} landed there",
                text("to"),
                entry.detail["number"]
            ),
            None,
        ),
        "merging" => (
            format!(
                "asked to land this ({})",
                text("strategy").replace('_', "-")
            ),
            None,
        ),
        "merge_failed" => (
            format!("Did not land: {}", text("message")),
            Some(Tone::Danger),
        ),
        "merged" if entry.author.is_none() => (
            format!("Landed by a push as {}", short("to")),
            Some(Tone::Success),
        ),
        "merged" => (
            format!("landed this as {}", short("to")),
            Some(Tone::Success),
        ),
        other => (other.into(), None),
    };
    let agent = entry.author.as_ref().is_some_and(|a| a.agent.is_some());
    ui::Moment {
        time: entry.at_ms,
        actor: entry
            .author
            .map(|a| a.account)
            .filter(|id| account::is_person(id)),
        text: if agent {
            format!("via agent · {line}")
        } else {
            line
        },
        tone,
        ..Default::default()
    }
}

/// The controls someone who may write has.
fn controls(pull: &Pull, checks: &[Check]) -> Vec<Value> {
    let step = |op: &str, confirm: Option<&str>| {
        ui::action(op, Some(json!({"number": pull.number})), confirm)
    };
    match pull.state {
        State::Draft => vec![
            ui::button("Ready to land", step("ready", None), None),
            ui::button(
                "Close",
                step("close", Some("Close this pull request?")),
                Some(Tone::Danger),
            ),
        ],
        State::Open => {
            let mut nodes: Vec<Value> = if checks::refusal(checks).is_some() {
                vec![]
            } else {
                store::settings()
                    .strategies
                    .iter()
                    .map(|strategy| land(pull, *strategy))
                    .collect()
            };
            nodes.push(ui::button(
                "Make a draft",
                step("draft", None),
                Some(Tone::Muted),
            ));
            nodes.push(ui::button(
                "Close",
                step("close", Some("Close this pull request?")),
                Some(Tone::Danger),
            ));
            nodes
        }
        State::Closed => vec![ui::button("Reopen", step("reopen", None), None)],
        State::Merging | State::Merged => vec![],
    }
}

fn land(pull: &Pull, strategy: Strategy) -> Value {
    ui::button(
        strategy.label(),
        ui::action(
            "merge",
            Some(json!({
                "number": pull.number,
                "strategy": strategy,
                "expected_head": pull.head_sha,
            })),
            Some(&format!("Land {} on {}?", pull.head, pull.base)),
        ),
        None,
    )
}

/// The required checks, each with its build.
fn required(ctx: &SlotContext, checks: &[Check]) -> Value {
    let base = context::base_path(ctx, false);
    let mut nodes = vec![ui::heading("Required checks", 3)];
    nodes.extend(checks.iter().map(|check| {
        let (text, tone) = match check.verdict {
            Verdict::Missing => ("Waiting", Tone::Muted),
            Verdict::Running => ("Running", Tone::Warning),
            Verdict::Passed => ("Passed", Tone::Success),
            Verdict::Failed => ("Did not pass", Tone::Danger),
        };
        let name = format!("{} / {}", check.project, check.pipeline);
        ui::row(vec![
            ui::badge(text, tone),
            match (&base, &check.run_id) {
                (Some(base), Some(run)) => ui::link(name, format!("{base}/x/{BUILDS}/{run}")),
                _ => ui::text(&name),
            },
        ])
    }));
    ui::stack(nodes)
}

fn commit(ctx: &SlotContext, sha: &str) -> Value {
    let short: String = sha.chars().take(10).collect();
    match context::base_path(ctx, false) {
        Some(base) => ui::link(short, format!("{base}/change/{sha}")),
        None => ui::mono(short),
    }
}

fn detail(ctx: &SlotContext, number: u32) -> Result<Value, Error> {
    let pull = store::read(number)?;
    let write = has_right(ctx, "write");
    let edit = write.then(|| ui::action("edit", Some(json!({"number": number})), None));
    let mut main = vec![
        ui::heading_editable(
            &pull.title,
            2,
            Some(&format!("#{number}")),
            "title",
            Some(256),
            edit.clone(),
        ),
        ui::row(vec![
            ui::badge(label(pull.state), tone(pull.state)),
            person(&pull.author),
            ui::mono(&pull.head),
            ui::text("into"),
            ui::mono(&pull.base),
        ]),
    ];
    if let Some(problem) = &pull.problem {
        main.push(ui::alert(
            Tone::Danger,
            "It did not land",
            Some(ui::text(&problem.message)),
        ));
    }
    if pull.state == State::Merging {
        main.push(ui::alert(
            Tone::Info,
            "Landing",
            Some(ui::text(
                "The forge is preparing the commits and moving the branch.",
            )),
        ));
    }
    if write {
        main.push(ui::markdown_editor(
            "body",
            &pull.body,
            Some("Description"),
            edit,
        ));
        let checks = match pull.state {
            State::Draft | State::Open => checks::of(&pull, &store::settings())?,
            _ => vec![],
        };
        if !checks.is_empty() {
            main.push(required(ctx, &checks));
        }
        let controls = controls(&pull, &checks);
        if !controls.is_empty() {
            main.push(ui::row(controls));
        }
    } else if !pull.body.is_empty() {
        main.push(ui::markdown(&pull.body));
    }
    // A landed branch may be gone and its commits rewritten: show what landed.
    let shown = pull.merged_sha.as_deref().unwrap_or(&pull.head_sha);
    main.push(ui::diff_range(&pull.base_sha, shown));
    main.push(ui::timeline(
        store::history(number)?.into_iter().map(moment).collect(),
    ));
    let mut facts = vec![("Head".to_owned(), commit(ctx, &pull.head_sha))];
    if let Some(sha) = &pull.merged_sha {
        facts.push(("Landed as".to_owned(), commit(ctx, sha)));
    }
    if let Some(by) = &pull.merged_by {
        facts.push(("Landed by".to_owned(), person(by)));
    }
    Ok(ui::split(main, vec![ui::kv(facts)]))
}

/// The open pull requests of the commit a change page shows.
fn change(ctx: &SlotContext) -> Result<Value, Error> {
    let sha = ctx
        .git_ref
        .clone()
        .ok_or_else(|| Error::invalid("commit required"))?;
    let (pulls, _) = store::list(&Filter {
        sha: Some(sha),
        state: Some("all".into()),
        ..Filter::default()
    })?;
    if pulls.is_empty() {
        return Ok(ui::empty("No pull request for this commit", None));
    }
    Ok(ui::stack(
        pulls
            .iter()
            .map(|pull| {
                ui::row(vec![
                    ui::badge(label(pull.state), tone(pull.state)),
                    ui::link(
                        format!("#{} {}", pull.number, pull.title),
                        pull.number.to_string(),
                    ),
                ])
            })
            .collect(),
    ))
}

pub fn render(renderer: &str, ctx: &SlotContext) -> Result<String, Error> {
    let content = match renderer {
        "pulls" => queue(ctx),
        "new" => new()?,
        "pull" => detail(
            ctx,
            route_param(ctx, "number")
                .and_then(|n| n.parse().ok())
                .ok_or_else(|| Error::not_found("pull request"))?,
        )?,
        "change" => change(ctx)?,
        _ => return Err(Error::not_found("renderer")),
    };
    let mut events = vec![
        "x.pulls.tartan.rawkode.academy.pull.created",
        "x.pulls.tartan.rawkode.academy.pull.updated",
    ];
    if has_right(ctx, "write") {
        events.push("ci.run.updated");
    }
    Ok(ui::doc_refreshing(content, &events).to_string())
}
