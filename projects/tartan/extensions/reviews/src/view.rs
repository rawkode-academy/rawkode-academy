//! Views use the same mutations and optimistic versions as agent tools.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, account, context, has_right, route_param};

use crate::model::{Author, Note, Review, State};
use crate::pulls;
use crate::store::{self, Entry, Filter};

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
            tartan_ext::issues::IssueKeys::from_context(ctx).key(number),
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

fn pull_link(ctx: &SlotContext, number: u32) -> Option<Value> {
    context::base_path(ctx, false).map(|base| {
        ui::link(
            format!("Open pull request #{number}"),
            format!("{base}/x/{}/{number}", pulls::PULLS),
        )
    })
}

/// A comment or an answer, after the place it is about.
fn note(note: &Note) -> Value {
    let place = match &note.question {
        Some(question) => question.clone(),
        None if note.headings.is_empty() => note.path.clone().unwrap_or_default(),
        None => note.headings.join(" › "),
    };
    if place.is_empty() {
        ui::text(&note.body)
    } else {
        let colon = if place.ends_with('?') { "" } else { ":" };
        ui::text(format!("{place}{colon} {}", note.body))
    }
}

/// How many of `history`, newest first, fit in a page that shows them twice. The newest always
/// does: one entry is limited to about this much.
fn fitting(history: &[Entry]) -> usize {
    let mut left = 20_480_usize;
    let fits = history
        .iter()
        .take_while(|entry| {
            let notes = entry.notes.iter().map(|note| note.bytes() + 128);
            let size = 256 + entry.body.len() + notes.sum::<usize>();
            let fits = left >= size;
            left = left.saturating_sub(size);
            fits
        })
        .count();
    fits.max(1).min(history.len())
}

/// `end` is the last part of the line: the version, or the commit it was said on.
fn moment(entry: Entry, end: String) -> ui::Moment {
    let (action, tone) = match entry.action.as_str() {
        "approve" => ("approved this commit", Some(Tone::Success)),
        "request_changes" => ("requested changes", Some(Tone::Warning)),
        "comment" => ("commented", None),
        "withdraw" => ("withdrew the request", Some(Tone::Muted)),
        "superseded" => (
            "The branch moved. This review no longer applies.",
            Some(Tone::Muted),
        ),
        _ if entry.author.is_none() => ("An approval is needed", None),
        _ => ("requested a review", None),
    };
    let agent = if entry.author.as_ref().is_some_and(|a| a.agent.is_some()) {
        "via agent · "
    } else {
        ""
    };
    let mut said: Vec<Value> = entry.notes.iter().map(note).collect();
    if !entry.body.is_empty() {
        said.insert(0, ui::text(entry.body));
    }
    ui::Moment {
        time: entry.at_ms,
        actor: entry
            .author
            .map(|a| a.account)
            .filter(|id| account::is_person(id)),
        text: format!("{agent}{action} · {end}"),
        body: (!said.is_empty()).then(|| ui::stack(said)),
        comment: entry.action == "comment",
        tone,
        ..Default::default()
    }
}

/// The panel beside a pull request: what needs an approval, what was said, and the draft of the
/// viewer's own review.
fn pull(ctx: &SlotContext) -> Result<Value, Error> {
    let number = ctx
        .entity
        .as_ref()
        .and_then(|e| e.id.parse().ok())
        .ok_or_else(|| Error::invalid("pull request required"))?;
    let pull = pulls::read(ctx, number)?;
    let review = store::of_pull(number)?.filter(|review| review.sha == pull.head_sha);
    let mut history = store::pull_history(number)?;
    history.truncate(fitting(&history));
    let open = pull.under_way();
    let needs = if open {
        match pull.needs() {
            Err(Error::NotFound(_)) => Some("Its commits aren't here yet.".into()),
            needs => needs?,
        }
    } else {
        review.as_ref().and_then(|review| review.needs.clone())
    };
    if needs.is_none() && history.is_empty() {
        return Ok(ui::text_toned(
            "This pull request needs no approval.",
            Tone::Muted,
        ));
    }

    let approved = review.as_ref().is_some_and(|r| r.approval.is_some());
    let state = review.as_ref().map_or(State::Pending, |r| r.state);
    let mut nodes = vec![ui::row(vec![match (&needs, state) {
        (_, State::Approved | State::ChangesRequested) => badge(state),
        (Some(_), _) if open => ui::badge("Needs an approval", Tone::Info),
        _ => badge(state),
    }])];
    if let Some(needs) = needs.as_ref().filter(|_| open && !approved) {
        nodes.push(ui::text(needs));
        nodes.push(ui::text_toned(
            "The repository's owners and people with reviews.approve can approve it, signed in with a browser.",
            Tone::Muted,
        ));
    }
    if let Some(reason) = review
        .as_ref()
        .and_then(|r| r.not_landed.as_ref())
        .filter(|_| open)
    {
        nodes.push(ui::alert(
            Tone::Warning,
            "Approved, but not landed",
            Some(ui::text(reason)),
        ));
    }

    let viewer = Author::of(ctx.viewer.as_ref()).ok();
    let by = pulls::standing(ctx);
    if let Some(viewer) =
        viewer.filter(|_| open && (by.write || by.approver || has_right(ctx, "participate")))
    {
        let standing = review.unwrap_or_else(|| pull.review(needs.clone()));
        let covering = Review { needs, ..standing };
        nodes.push(ui::review_draft(&ui::ReviewDraft {
            id: number.to_string(),
            sha: &pull.head_sha,
            since: history
                .iter()
                .filter(|entry| {
                    entry
                        .author
                        .as_ref()
                        .is_some_and(|a| a.account == viewer.account)
                })
                .map(|entry| entry.sha.as_str())
                .find(|sha| !sha.is_empty() && *sha != pull.head_sha),
            notes: notes(&history),
            payload: json!({"pull": number, "sha": pull.head_sha}),
            approve: if approved {
                Some("This commit is approved.")
            } else {
                covering.refusal(&viewer, "approve", by)
            },
            send_back: covering.refusal(&viewer, "request_changes", by),
        }));
    }
    nodes.push(ui::timeline(
        history
            .into_iter()
            .rev()
            // A fresh request says nothing that the state above doesn't.
            .filter(|entry| entry.author.is_some())
            .map(|entry| {
                let end = format!("on {}", entry.sha.chars().take(10).collect::<String>());
                moment(entry, end)
            })
            .collect(),
    ));
    Ok(ui::stack(nodes))
}

/// Every comment and answer with a place, oldest first, for the page to show where it belongs.
fn notes(history: &[Entry]) -> Vec<Value> {
    history
        .iter()
        .rev()
        .flat_map(|entry| {
            entry.notes.iter().map(move |note| {
                let mut value = json!(note);
                value["at"] = json!(entry.at_ms);
                value["sha"] = json!(entry.sha);
                if let Some(author) = &entry.author {
                    value["by"] = json!(author.account);
                    value["agent"] = json!(author.agent.is_some());
                }
                value
            })
        })
        .collect()
}

fn detail(ctx: &SlotContext, id: &str, before: Option<u32>) -> Result<Value, Error> {
    let review = store::read(id)?;
    let mut nodes = vec![ui::heading(&review.title, 2), summary(ctx, &review, true)];
    let mut entries = store::history(id, before)?;
    entries.truncate(fitting(&entries));
    let oldest = entries.last().map(|e| e.version).unwrap_or_default();
    if oldest > 1 {
        nodes.push(ui::link("Earlier feedback", format!("{id}/{oldest}")));
    }
    let moments = entries
        .into_iter()
        .rev()
        .map(|entry| {
            let version = entry.version;
            moment(entry, format!("v{version}"))
        })
        .collect();
    nodes.push(ui::timeline(moments));
    if before.is_some() {
        nodes.push(ui::link("Latest feedback", id));
    } else if let Some(number) = review.pull {
        nodes.extend(pull_link(ctx, number));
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
            && viewer.as_ref().is_some_and(|actor| {
                review
                    .refusal(actor, "approve", pulls::standing(ctx))
                    .is_none()
            })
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
        "pull" => pull(ctx)?,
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
            "x.pulls.tartan.rawkode.academy.pull.updated",
        ],
    )
    .to_string())
}
