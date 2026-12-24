//! The repository queue and the issue's delivery panel.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, account, context, has_right, route_param};

use crate::model::{Outcome, Priority, Who, Work};
use crate::store::{self, Filter};

fn person(who: &Who) -> Value {
    let node = if account::is_person(&who.account) {
        ui::person(&who.account)
    } else {
        ui::text(&who.account)
    };
    if who.agent.is_some() {
        ui::row(vec![ui::badge("Agent", Tone::Info), node])
    } else {
        node
    }
}

fn indicators(work: &Work) -> Vec<Value> {
    let mut nodes = vec![];
    if !work.open {
        nodes.push(ui::badge("Closed", Tone::Muted));
    }
    if work.priority != Priority::Normal {
        nodes.push(ui::badge(
            work.priority.label(),
            if work.priority == Priority::Urgent {
                Tone::Warning
            } else {
                Tone::Neutral
            },
        ));
    }
    if !work.milestone.is_empty() {
        nodes.push(ui::badge(&work.milestone, Tone::Info));
    }
    if !work.blocker.is_empty() {
        nodes.push(ui::badge("Blocked", Tone::Danger));
    }
    if work.shipped() {
        nodes.push(ui::badge("Production", Tone::Success));
    }
    if let Some(owner) = work.owner.as_ref() {
        nodes.push(person(owner));
    } else if work.open {
        nodes.push(ui::text_toned("Unclaimed", Tone::Muted));
    }
    nodes
}

fn claim(work: &Work, ctx: &SlotContext) -> Option<Value> {
    if !work.open || !has_right(ctx, "write") {
        return None;
    }
    let who = Who::of(ctx.viewer.as_ref()).ok()?;
    let (id, title) = match work.owner.as_ref() {
        None => ("claim", "Claim"),
        Some(owner) if who.can_release(owner) => ("release", "Release claim"),
        _ => return None,
    };
    let payload = json!({"number":work.number,"version":work.version});
    Some(ui::button(title, ui::action(id, Some(payload), None), None))
}

fn queue(ctx: &SlotContext) -> Result<Value, Error> {
    let filter = route_param(ctx, "filter").unwrap_or("open");
    let before = route_param(ctx, "before").and_then(|s| s.parse().ok());
    let (cards, next) = store::queue(
        Filter {
            filter: Some(filter.into()),
            before,
            ..Filter::default()
        },
        ctx,
    )?;
    let counts = store::summary()?;
    let mut views = vec![
        ("open", "Open"),
        ("unclaimed", "Available"),
        ("blocked", "Blocked"),
        ("shipped", "Production"),
        ("closed", "Closed"),
    ];
    if has_right(ctx, "write") {
        views.insert(1, ("mine", "My work"));
    }
    let mut nodes = vec![
        ui::heading_subtitled(
            "Delivery",
            2,
            "Plan open issues, pick up work and follow reported releases.",
        ),
        ui::grid(
            ["Open", "Unclaimed", "Blocked", "Shipped"]
                .iter()
                .map(|label| {
                    ui::stat(
                        label,
                        counts[label.to_lowercase()].as_f64().unwrap_or_default(),
                    )
                })
                .collect(),
            4,
        ),
        ui::nav(
            "Work queues",
            &views
                .iter()
                .map(|(key, label)| ui::NavItem {
                    text: label,
                    href: format!("queue/{key}"),
                    icon: None,
                    note: None,
                    current: *key == filter,
                })
                .collect::<Vec<_>>(),
        ),
    ];
    let keys = tartan_ext::issues::IssueKeys::from_context(ctx);
    for work in &cards {
        let mut row = vec![ui::link(
            format!("{} {}", keys.key(work.number), work.title),
            format!("issue/{}", work.number),
        )];
        row.extend(indicators(work));
        if let Some(button) = claim(work, ctx) {
            row.push(button);
        }
        nodes.push(ui::row(row));
    }
    if cards.is_empty() {
        nodes.push(ui::empty(
            "No work in this queue",
            Some("Open an issue to start tracking its delivery."),
        ));
    }
    if let Some(cursor) = next {
        nodes.push(ui::link("More work", format!("queue/{filter}/{cursor}")));
    }
    Ok(ui::stack(nodes))
}

fn report_links(ctx: &SlotContext, work: &Work) -> Vec<Value> {
    let mut nodes = vec![];
    for evidence in [&work.check, &work.staging, &work.production]
        .into_iter()
        .flatten()
    {
        let tone = match evidence.outcome {
            Outcome::Success => Tone::Success,
            Outcome::Failure => Tone::Danger,
            Outcome::RolledBack => Tone::Warning,
        };
        let short = evidence.sha.chars().take(10).collect::<String>();
        let commit = match context::base_path(ctx, false) {
            Some(base) => ui::link(short, format!("{base}/change/{}", evidence.sha)),
            None => ui::mono(short),
        };
        nodes.push(ui::row(vec![
            ui::label(evidence.stage.label()),
            ui::badge(evidence.outcome.label(), tone),
            commit,
            ui::link("Run evidence", &evidence.url),
        ]));
    }
    nodes
}

fn forms(work: &Work) -> Vec<Value> {
    let payload = json!({"number":work.number,"version":work.version});
    let mut nodes = vec![];
    if work.open {
        let mut milestone = ui::input("milestone", Some("Milestone"), false);
        milestone["value"] = json!(work.milestone);
        let mut blocker = ui::input("blocker", Some("Blocker (clear to unblock)"), false);
        blocker["value"] = json!(work.blocker);
        let priority = ui::select(
            "priority",
            Some("Priority"),
            &[
                ("urgent", "Urgent"),
                ("normal", "Normal"),
                ("later", "Later"),
            ],
            Some(work.priority.label()),
        );
        nodes.push(ui::section(
            "Plan",
            vec![ui::form(
                vec![priority, milestone, blocker],
                "Save plan",
                ui::action("plan", Some(payload.clone()), None),
            )],
        ));
    }
    nodes.push(ui::section(
        "Record a run",
        vec![
            ui::text_toned(
                "This adds evidence to the issue. It does not run CI or deploy code.",
                Tone::Muted,
            ),
            ui::form(
                vec![
                    ui::select(
                        "stage",
                        Some("Stage"),
                        &[
                            ("check", "Check"),
                            ("staging", "Staging"),
                            ("production", "Production"),
                        ],
                        Some("check"),
                    ),
                    ui::select(
                        "outcome",
                        Some("Result"),
                        &[
                            ("success", "Success"),
                            ("failure", "Failure"),
                            ("rolled_back", "Rolled back"),
                        ],
                        Some("success"),
                    ),
                    ui::input("sha", Some("Full commit id"), true),
                    ui::input("url", Some("HTTPS link to the run"), true),
                ],
                "Record result",
                ui::action("report", Some(payload), None),
            ),
        ],
    ));
    nodes
}

fn detail(ctx: &SlotContext, number: u32, panel: bool) -> Result<Value, Error> {
    let work = match store::read(number) {
        Err(Error::NotFound(_)) if panel => {
            return Ok(ui::text_toned("Waiting for the issue event.", Tone::Muted));
        }
        other => other?,
    };
    let mut nodes = vec![];
    if !panel && let Some(base) = context::base_path(ctx, true) {
        nodes.push(ui::link(
            format!(
                "{} {}",
                tartan_ext::issues::IssueKeys::from_context(ctx).key(number),
                work.title
            ),
            format!("{base}/x/issues.tartan.rawkode.academy/{number}"),
        ));
    }
    let mut row = indicators(&work);
    if let Some(button) = claim(&work, ctx) {
        row.push(button);
    }
    if !row.is_empty() {
        nodes.push(ui::row(row));
    }
    if !work.blocker.is_empty() {
        nodes.push(ui::alert(
            Tone::Warning,
            "Blocked",
            Some(ui::text(&work.blocker)),
        ));
    }
    let runs = report_links(ctx, &work);
    if !runs.is_empty() {
        nodes.push(ui::section("Latest reported results", runs));
    }
    if panel {
        nodes.push(ui::link("Plan and history", format!("issue/{number}")));
        return Ok(ui::stack(nodes));
    }
    let mut reviews = vec![];
    if let Some(base) = context::base_path(ctx, true) {
        for r in store::reviews(number)? {
            let (Some(id), Some(title), Some(state), Some(sha)) = (
                r["id"].as_str(),
                r["title"].as_str(),
                r["state"].as_str(),
                r["sha"].as_str(),
            ) else {
                continue;
            };
            reviews.push(ui::row(vec![
                ui::link(
                    title,
                    format!("{base}/x/reviews.tartan.rawkode.academy/{id}"),
                ),
                ui::badge(state.replace('_', " "), Tone::Info),
                ui::mono(sha.chars().take(10).collect::<String>()),
            ]));
        }
    }
    if !reviews.is_empty() {
        nodes.push(ui::section("Linked reviews", reviews));
    }
    let before = route_param(ctx, "before").and_then(|s| s.parse().ok());
    if has_right(ctx, "write") && before.is_none() {
        nodes.extend(forms(&work));
    }
    let mut moments = Vec::new();
    let entries = store::history(number, before)?;
    for entry in entries.iter().rev() {
        let mut body = None;
        let action = match entry["action"].as_str() {
            Some("report") => {
                let e: crate::model::Evidence = store::decode(entry["evidence"].clone())?;
                body = Some(ui::link(
                    format!(
                        "{} · {} · {}",
                        e.stage.label(),
                        e.outcome.label(),
                        e.sha.chars().take(10).collect::<String>()
                    ),
                    &e.url,
                ));
                "reported a run"
            }
            Some("claim") => "claimed this issue",
            Some("release") => "released the claim",
            Some("plan") => {
                let plan = &entry["plan"];
                let mut fields = vec![ui::label(plan["priority"].as_str().unwrap_or("normal"))];
                if let Some(milestone) = plan["milestone"].as_str().filter(|s| !s.is_empty()) {
                    fields.push(ui::badge(milestone, Tone::Info));
                }
                if let Some(blocker) = plan["blocker"].as_str().filter(|s| !s.is_empty()) {
                    fields.push(ui::text_toned(blocker, Tone::Warning));
                }
                body = Some(ui::row(fields));
                "updated the plan"
            }
            _ if entry["open"] == false => "Issue closed",
            _ => "Issue opened or updated",
        };
        let actor = &entry["actor"];
        let agent = if actor["agent"].is_string() {
            "via agent · "
        } else {
            ""
        };
        moments.push(ui::Moment {
            time: entry["at_ms"].as_u64().unwrap_or_default(),
            actor: actor["account"]
                .as_str()
                .filter(|id| account::is_person(id))
                .map(str::to_owned),
            text: format!("{agent}{action} · v{}", entry["version"]),
            body,
            ..Default::default()
        });
    }
    let mut activity = vec![ui::timeline(moments)];
    if let Some(v) = entries
        .last()
        .and_then(|e| e["version"].as_u64())
        .filter(|v| *v > 1)
    {
        activity.push(ui::link("Older activity", format!("issue/{number}/{v}")));
    }
    if before.is_some() {
        activity.push(ui::link("Latest activity", format!("issue/{number}")));
    }
    nodes.push(ui::section("Activity", activity));
    Ok(ui::stack(nodes))
}

pub fn render(renderer: &str, ctx: &SlotContext) -> Result<String, Error> {
    let root = match renderer {
        "queue" => queue(ctx)?,
        "detail" | "issue" => {
            let id = if renderer == "issue" {
                ctx.entity.as_ref().map(|e| e.id.as_str())
            } else {
                route_param(ctx, "number")
            };
            let number = id
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| Error::invalid("issue number needed"))?;
            detail(ctx, number, renderer == "issue")?
        }
        _ => return Err(Error::not_found("delivery renderer")),
    };
    Ok(ui::doc_refreshing(
        root,
        &[
            "x.delivery.tartan.rawkode.academy.work.updated",
            "x.delivery.tartan.rawkode.academy.run.reported",
            "x.issues.tartan.rawkode.academy.issue.updated",
            "x.issues.tartan.rawkode.academy.issue.created",
            "x.reviews.tartan.rawkode.academy.review.created",
            "x.reviews.tartan.rawkode.academy.review.updated",
        ],
    )
    .to_string())
}
