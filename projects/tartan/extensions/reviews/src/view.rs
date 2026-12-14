//! Views use the same mutations and optimistic versions as agent tools.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, account, context, has_right, route_param};

use crate::model::{Author, Review, State};
use crate::store::{self, Filter};

fn person(author: &Author) -> Value {
    let mut who = if account::is_person(&author.account) {
        ui::person(&author.account)
    } else {
        ui::text(&author.account)
    };
    if author.agent.is_some() {
        who = ui::row(vec![ui::badge("Agent", Tone::Info), who]);
    }
    who
}

fn badge(state: State) -> Value {
    ui::badge(
        state.label(),
        match state {
            State::Pending => Tone::Info,
            State::Approved => Tone::Success,
            State::ChangesRequested => Tone::Warning,
            _ => Tone::Muted,
        },
    )
}

fn summary(ctx: &SlotContext, review: &Review, detail: bool) -> Value {
    let mut row = vec![badge(review.state)];
    if detail {
        row.push(ui::mono(&review.ref_name));
    } else {
        row.push(ui::link(&review.title, &review.id));
    }
    let short = review.sha.chars().take(10).collect::<String>();
    if let Some(base) = context::base_path(ctx, false) {
        row.push(ui::link(short, format!("{base}/change/{}", review.sha)));
    } else {
        row.push(ui::mono(short));
    }
    if let (Some(number), Some(base)) = (review.issue, context::base_path(ctx, true)) {
        row.push(ui::link(
            format!("#{number}"),
            format!("{base}/x/{}/{number}", store::ISSUES),
        ));
    }
    row.push(person(&review.requester));
    if let Some(reviewer) = &review.reviewer {
        row.push(ui::text("Reviewer"));
        row.push(ui::person(reviewer));
    }
    ui::row(row)
}

fn detail(ctx: &SlotContext, id: &str, before: Option<u32>) -> Result<Value, Error> {
    let review = store::read(id)?;
    let mut nodes = vec![ui::heading(&review.title, 2), summary(ctx, &review, true)];
    let entries = store::history(id, before)?;
    let oldest = entries.last().map(|e| e.version).unwrap_or_default();
    if oldest > 1 {
        nodes.push(ui::link("Earlier feedback", format!("{id}/{oldest}")));
    }
    let moments = entries
        .into_iter()
        .rev()
        .map(|entry| {
            let (action, tone) = match entry.action.as_str() {
                "approve" => ("approved this commit", Some(Tone::Success)),
                "request_changes" => ("requested changes", Some(Tone::Warning)),
                "comment" => ("commented", None),
                "withdraw" => ("withdrew the request", Some(Tone::Muted)),
                "superseded" => (
                    "The branch moved. This review no longer applies.",
                    Some(Tone::Muted),
                ),
                _ => ("requested a review", None),
            };
            let agent = if entry.author.as_ref().is_some_and(|a| a.agent.is_some()) {
                "via agent · "
            } else {
                ""
            };
            ui::Moment {
                time: entry.at_ms,
                actor: entry
                    .author
                    .map(|a| a.account)
                    .filter(|id| account::is_person(id)),
                text: format!("{agent}{action} · v{}", entry.version),
                body: (!entry.body.is_empty()).then(|| ui::text(entry.body)),
                comment: entry.action == "comment",
                tone,
                ..Default::default()
            }
        })
        .collect();
    nodes.push(ui::timeline(moments));
    if before.is_some() {
        nodes.push(ui::link("Latest feedback", id));
    } else if review.state.active() {
        let payload = json!({"id": id, "version":review.version});
        let write = has_right(ctx, "write");
        let viewer = Author::of(ctx.viewer.as_ref()).ok();
        let self_review = viewer
            .as_ref()
            .is_some_and(|actor| actor.account == review.requester.account);
        let participate = write || has_right(ctx, "participate");
        if participate {
            nodes.push(ui::form(
                vec![ui::textarea("body", Some("Comment"), true)],
                "Comment",
                ui::action("comment", Some(payload.clone()), None),
            ));
        }
        if write && self_review {
            nodes.push(ui::text_toned(
                "A different account must decide this review.",
                Tone::Muted,
            ));
            nodes.push(ui::button(
                "Withdraw request",
                ui::action("withdraw", Some(payload), Some("Withdraw this review?")),
                Some(Tone::Danger),
            ));
        } else if participate
            && viewer
                .as_ref()
                .is_some_and(|actor| review.can_decide(actor, write))
        {
            nodes.push(ui::form(
                vec![
                    ui::select(
                        "decision",
                        Some("Review decision"),
                        &[
                            ("request_changes", "Request changes"),
                            ("approve", "Approve"),
                        ],
                        Some("request_changes"),
                    ),
                    ui::textarea("body", Some("Reason (required for changes)"), false),
                ],
                "Submit review",
                ui::action("decide", Some(payload), None),
            ));
        }
    }
    Ok(ui::stack(nodes))
}

fn queue(ctx: &SlotContext, filter: Filter, panel: bool) -> Result<Value, Error> {
    let mine = filter.reviewer.is_some();
    let (reviews, next) = store::list(filter)?;
    let mut nodes = vec![];
    if !panel {
        nodes.push(ui::heading_subtitled(
            if mine { "Assigned to me" } else { "Reviews" },
            2,
            "Decisions apply to one commit and expire when the branch moves.",
        ));
        if mine {
            nodes.push(ui::link("All reviews", "older"));
        } else if has_right(ctx, "write") || has_right(ctx, "participate") {
            nodes.push(ui::link("Assigned to me", "mine"));
        }
        if has_right(ctx, "write") {
            nodes.push(ui::link("Request review", "new"));
        }
    }
    let displayed = if panel { 5 } else { 20 };
    for review in reviews.iter().take(displayed) {
        nodes.push(summary(ctx, review, false));
    }
    if reviews.is_empty() {
        nodes.push(ui::empty("No reviews yet", None));
    }
    if !panel && let Some(before) = next {
        let route = if mine { "mine" } else { "older" };
        nodes.push(ui::link("Older reviews", format!("{route}/{before}")));
    }
    Ok(ui::stack(nodes))
}

fn picker(before: Option<i64>) -> Result<Value, Error> {
    let (heads, next) = store::heads(before)?;
    let mut nodes = vec![ui::heading_subtitled(
        "Choose a branch",
        2,
        "Review a pushed commit in this project or repository.",
    )];
    if heads.is_empty() {
        nodes.push(ui::empty(
            "No branches to review",
            Some("Push a branch to start a review."),
        ));
    }
    for head in heads {
        nodes.push(ui::row(vec![
            ui::link(
                head.ref_name.trim_start_matches("refs/heads/"),
                format!("tip/{}", head.seq),
            ),
            ui::mono(&head.sha[..10]),
        ]));
    }
    if let Some(cursor) = next {
        nodes.push(ui::link("More branches", format!("new/{cursor}")));
    }
    Ok(ui::stack(nodes))
}

fn selected(ctx: &SlotContext, seq: i64) -> Result<Value, Error> {
    let Some(head) = store::selected(seq)? else {
        return Ok(ui::stack(vec![
            ui::text("That branch moved after you selected it."),
            ui::link("Choose a current tip", "new"),
        ]));
    };
    let mut nodes = vec![
        ui::heading(head.ref_name.trim_start_matches("refs/heads/"), 2),
        ui::mono(&head.sha),
    ];
    if let Some(base) = context::base_path(ctx, false) {
        nodes.push(ui::link(
            "Inspect change",
            format!("{base}/change/{}", head.sha),
        ));
    }
    if has_right(ctx, "write") {
        nodes.push(request_form(
            vec![],
            json!({"sha":head.sha,"ref_name":head.ref_name}),
        ));
    }
    Ok(ui::stack(nodes))
}

fn request_form(mut fields: Vec<Value>, payload: Value) -> Value {
    fields.extend([
        ui::input("title", Some("What should the reviewer check?"), true),
        ui::input("issue", Some("Related issue number (optional)"), false),
        ui::account_input(
            "reviewer",
            Some("Reviewer (optional, otherwise any other writer)"),
            false,
        ),
    ]);
    ui::form(
        fields,
        "Request review",
        ui::action("request", Some(payload), None),
    )
}

fn change(ctx: &SlotContext) -> Result<Value, Error> {
    let sha = ctx
        .git_ref
        .as_deref()
        .ok_or_else(|| Error::invalid("commit required"))?;
    let branches = store::branches(sha)?;
    let mut nodes = vec![queue(
        ctx,
        Filter {
            sha: Some(sha.into()),
            ..Filter::default()
        },
        true,
    )?];
    if has_right(ctx, "write") {
        if branches.is_empty() {
            nodes.push(ui::text_toned(
                "New reviews require the current tip of a pushed branch.",
                Tone::Muted,
            ));
        } else {
            let options: Vec<_> = branches
                .iter()
                .map(|name| (name.as_str(), name.trim_start_matches("refs/heads/")))
                .collect();
            nodes.push(request_form(
                vec![ui::select(
                    "ref_name",
                    Some("Branch"),
                    &options,
                    Some(options[0].0),
                )],
                json!({"sha":sha}),
            ));
        }
    }
    Ok(ui::stack(nodes))
}

pub fn render(renderer: &str, ctx: &SlotContext) -> Result<String, Error> {
    let content = match renderer {
        "reviews" => {
            let page = route_param(ctx, "before");
            match route_param(ctx, "id") {
                None => queue(ctx, Filter::default(), false)?,
                Some("new") => picker(page.and_then(|s| s.parse().ok()))?,
                Some("tip") => selected(
                    ctx,
                    page.and_then(|s| s.parse().ok())
                        .ok_or_else(|| Error::invalid("branch tip required"))?,
                )?,
                Some("mine") => queue(
                    ctx,
                    Filter {
                        reviewer: Some(Author::of(ctx.viewer.as_ref())?.account),
                        active: Some(true),
                        before: page.and_then(|s| s.parse().ok()),
                        ..Filter::default()
                    },
                    false,
                )?,
                Some("older") => queue(
                    ctx,
                    Filter {
                        before: page.and_then(|s| s.parse().ok()),
                        ..Filter::default()
                    },
                    false,
                )?,
                Some(id) => detail(ctx, id, page.and_then(|s| s.parse().ok()))?,
            }
        }
        "change" => change(ctx)?,
        "issue" => {
            let issue = ctx
                .entity
                .as_ref()
                .and_then(|e| e.id.parse().ok())
                .ok_or_else(|| Error::invalid("issue required"))?;
            queue(
                ctx,
                Filter {
                    issue: Some(issue),
                    ..Filter::default()
                },
                true,
            )?
        }
        _ => return Err(Error::not_found("renderer")),
    };
    Ok(ui::doc_refreshing(
        content,
        &[
            "x.reviews.tartan.rawkode.academy.review.created",
            "x.reviews.tartan.rawkode.academy.review.updated",
            "ref.updated",
        ],
    )
    .to_string())
}
