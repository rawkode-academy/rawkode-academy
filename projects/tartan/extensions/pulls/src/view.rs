//! Views use the same operations as agents' tools.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, account, context, has_right, host, may, route_param};

use crate::checks::{self, Check, Verdict};
use crate::model::{Asked, Author, Pull, State, Strategy};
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
    if has_right(ctx, "write") || has_right(ctx, "participate") {
        head.push(ui::link_button(
            "New pull request",
            "new",
            Some("plus"),
            true,
        ));
    }
    ui::stack(vec![ui::row(head), rows(current)])
}

fn new(ctx: &SlotContext) -> Result<Value, Error> {
    let settings = store::settings();
    let form = |mut fields: Vec<Value>| {
        fields.extend([
            ui::input(
                "base",
                Some(&format!("Into (empty for {})", settings.base)),
                false,
            ),
            ui::input("title", Some("Title"), true),
            ui::textarea("body", Some("Description, in Markdown"), false),
            ui::checkbox("draft", Some("Draft"), false),
        ]);
        ui::form(fields, "Open pull request", ui::action("open", None, None))
    };
    let mut nodes = vec![ui::heading("New pull request", 2)];
    if may(ctx, "open") {
        let branches = store::candidates(&settings.base)?;
        nodes.push(ui::heading("From a branch here", 3));
        if branches.is_empty() {
            nodes.push(ui::text("Push a branch, then open a pull request for it."));
        } else {
            let options: Vec<_> = branches.iter().map(|b| (b.as_str(), b.as_str())).collect();
            nodes.push(form(vec![ui::select(
                "head",
                Some("Branch"),
                &options,
                Some(options[0].0),
            )]));
        }
    }
    nodes.extend([
        ui::heading("From another repository", 3),
        ui::text("A fork on GitHub or any other public Git repository. CI waits until a maintainer has looked at the commits."),
        form(vec![
            ui::input(
                "remote",
                Some("Remote, such as https://github.com/ada/api"),
                true,
            ),
            ui::input("head", Some("Branch there"), true),
        ]),
    ]);
    Ok(ui::stack(nodes))
}

fn moment(entry: Entry, opening_recorded: bool) -> ui::Moment {
    let text = |key: &str| entry.detail[key].as_str().unwrap_or_default().to_owned();
    let short = |key: &str| text(key).chars().take(10).collect::<String>();
    let (line, tone) = match entry.action.as_str() {
        "opened" if entry.detail["from"].is_string() => {
            (format!("opened this from {}", text("from")), None)
        }
        "opened" => (format!("opened this at {}", short("sha")), None),
        "fetching" => ("asked for the branch again".into(), None),
        "fetched" => ("The branch was fetched and has nothing new".into(), None),
        "pushed" if text("from").is_empty() => (format!("Fetched at {}", short("to")), None),
        "fetch_failed" => (
            format!("The branch was not fetched: {}", text("message")),
            Some(Tone::Danger),
        ),
        "approved" => (
            format!("approved {} for CI", short("sha")),
            Some(Tone::Success),
        ),
        "approve_failed" => (
            format!("CI was not started: {}", text("message")),
            Some(Tone::Danger),
        ),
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
    let agent = (opening_recorded && entry.action == "opened")
        || entry.author.as_ref().is_some_and(|a| a.agent.is_some());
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

/// The controls of someone who may `change` it, and of someone who may `land` it.
fn controls(pull: &Pull, checks: &[Check], change: bool, lands: bool) -> Vec<Value> {
    let now = host::now_ms();
    let step = |op: &str, confirm: Option<&str>| {
        ui::action(op, Some(json!({"number": pull.number})), confirm)
    };
    let again = (pull.source.is_some() && !pull.fetching(now))
        .then(|| ui::button("Fetch again", step("update", None), Some(Tone::Muted)));
    let ways = || {
        let ready = lands && pull.mergeable(now).is_ok() && checks::refusal(checks).is_none();
        let strategies = ready.then(|| store::settings().strategies);
        let ways = strategies.into_iter().flatten();
        ways.map(|strategy| land(pull, strategy))
            .collect::<Vec<_>>()
    };
    match pull.state {
        State::Open if !change => ways(),
        _ if !change => vec![],
        State::Draft => {
            let mut nodes = vec![ui::button("Ready to land", step("ready", None), None)];
            nodes.extend(again);
            nodes.push(ui::button(
                "Close",
                step("close", Some("Close this pull request?")),
                Some(Tone::Danger),
            ));
            nodes
        }
        State::Open => {
            let mut nodes = ways();
            nodes.extend(again);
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
    let opening = if store::agent_notes(ctx) {
        store::opening_client(number).ok().flatten()
    } else {
        None
    };
    let change = store::may_change(&pull, ctx);
    let edit = change.then(|| ui::action("edit", Some(json!({"number": number})), None));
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
            match opening.as_deref() {
                Some(client) => {
                    let label = if client.is_empty() {
                        "Agent · unknown client".to_owned()
                    } else {
                        format!("Agent · opened via {client} (reported)")
                    };
                    let mut author = pull.author.clone();
                    author.agent = None;
                    ui::row(vec![ui::badge(&label, Tone::Info), person(&author)])
                }
                // Preserve legacy display until the backfill is verified.
                _ => person(&pull.author),
            },
            ui::mono(&pull.head),
            ui::text("into"),
            ui::mono(&pull.base),
        ]),
    ];
    // The configuration of no other branch says who may do what.
    if matches!(pull.state, State::Draft | State::Open)
        && pull.base == "main"
        && !pull.head_sha.is_empty()
    {
        main.push(ui::access_changes(&pull.base_sha, &pull.head_sha));
    }
    if let Some(problem) = &pull.problem {
        main.push(ui::alert(
            Tone::Danger,
            match problem.asked {
                Asked::Merge => "It did not land",
                Asked::Fetch => "The branch could not be fetched",
                Asked::Approve => "CI was not started",
            },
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
    if pull.fetching(host::now_ms()) {
        main.push(ui::alert(
            Tone::Info,
            "Fetching",
            Some(ui::text(format!("The forge is reading {}.", pull.head))),
        ));
    } else if pull.needs_approval() {
        main.push(approval(&pull, may(ctx, "builds.run")));
    }
    if change {
        main.push(ui::markdown_editor(
            "body",
            &pull.body,
            Some("Description"),
            edit,
        ));
    } else if !pull.body.is_empty() {
        main.push(ui::markdown(&pull.body));
    }
    let lands = may(ctx, "land");
    let checks = match pull.state {
        State::Draft | State::Open if lands || may(ctx, "builds.read") => {
            checks::of(&pull, &store::settings())?
        }
        _ => vec![],
    };
    if !checks.is_empty() {
        main.push(required(ctx, &checks));
    }
    let controls = controls(&pull, &checks, change, lands);
    if !controls.is_empty() {
        main.push(ui::row(controls));
    }
    // A landed branch may be gone and its commits rewritten: show what landed.
    let shown = pull.merged_sha.as_deref().unwrap_or(&pull.head_sha);
    if !shown.is_empty() {
        main.push(ui::diff_range(&pull.base_sha, shown));
    }
    main.push(ui::timeline(
        store::history(number)?
            .into_iter()
            .map(|entry| moment(entry, opening.is_some()))
            .collect(),
    ));
    let mut facts = vec![];
    if !pull.head_sha.is_empty() {
        facts.push(("Head".to_owned(), commit(ctx, &pull.head_sha)));
    }
    if let Some(source) = &pull.source {
        facts.push((
            "From".to_owned(),
            ui::link(source.url.clone(), source.url.clone()),
        ));
        if let Some(approval) = &source.approval
            && approval.commit == pull.head_sha
        {
            facts.push(("CI approved by".to_owned(), person(&approval.by)));
        }
    }
    if let Some(sha) = &pull.merged_sha {
        facts.push(("Landed as".to_owned(), commit(ctx, sha)));
    }
    if let Some(by) = &pull.merged_by {
        facts.push(("Landed by".to_owned(), person(by)));
    }
    Ok(ui::split(main, vec![ui::kv(facts)]))
}

/// Says that CI waits, with the button for those who may start it.
fn approval(pull: &Pull, starts: bool) -> Value {
    let short: String = pull.head_sha.chars().take(10).collect();
    let mut nodes = vec![ui::text(&if starts {
        format!("These commits come from another repository. Look at them before CI runs {short}.")
    } else {
        format!("A maintainer has to look at {short} before CI runs it.")
    })];
    if starts {
        nodes.push(ui::button(
            "Approve and run CI",
            ui::action(
                "approve",
                Some(json!({"number": pull.number, "expected_head": pull.head_sha})),
                Some(&format!("Run CI for {short} from {}?", pull.head)),
            ),
            None,
        ));
    }
    ui::alert(Tone::Warning, "CI has not run", Some(ui::stack(nodes)))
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
        "new" => new(ctx)?,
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
    if may(ctx, "builds.read") {
        events.push("ci.run.updated");
    }
    Ok(ui::doc_refreshing(content, &events).to_string())
}
