//! Reviews of pull requests: which of them need an approval, the approval itself, landing after
//! it, and the gate that holds the default branch to it.

use serde::Deserialize;
use tartan_ext::serde_json::{Value, json};
use tartan_ext::{
    EntityRef, Error, Event, SlotContext, calls, context, git, has_right, host, may, parse_json,
};

use crate::model::{Author, Feedback, Review, Standing, State, valid_sha};
use crate::rules::{DEFAULT_BRANCH, Rules};
use crate::store::{self, decode};

pub const PULLS: &str = "pulls.tartan.rawkode.academy";
/// The prefix of its events about one pull request.
pub const EVENTS: &str = "x.pulls.tartan.rawkode.academy.pull.";
/// The permission to approve, by the name the manifest gives it.
pub const APPROVE: &str = "approve";

/// What Pull requests says about one of its own.
#[derive(Clone, Debug, Deserialize)]
pub struct Pull {
    pub number: u32,
    pub title: String,
    pub state: String,
    pub author: Author,
    pub base: String,
    pub head: String,
    pub head_sha: String,
    pub updated_ms: u64,
}

impl Pull {
    pub fn under_way(&self) -> bool {
        matches!(self.state.as_str(), "draft" | "open")
    }

    /// What landing it needs an approval for, in words. Fails with `not-found` while its
    /// commits aren't here.
    pub fn needs(&self) -> Result<Option<String>, Error> {
        let rules = Rules::read();
        if self.base != DEFAULT_BRANCH || rules.is_empty() {
            return Ok(None);
        }
        let base = git::resolve(&format!("refs/heads/{DEFAULT_BRANCH}"))?
            .ok_or_else(|| Error::not_found("the default branch"))?;
        let covered = rules.change(&base, &self.head_sha)?;
        Ok(covered.any().then(|| covered.short()))
    }

    /// A new review of its commit. `needs` is what a rule asks an approval for.
    pub fn review(&self, needs: Option<String>) -> Review {
        Review {
            id: host::ulid(),
            ref_name: format!("refs/heads/{}", self.head),
            sha: self.head_sha.clone(),
            title: self.title.clone(),
            issue: None,
            requester: self.author.clone(),
            reviewer: None,
            state: State::Pending,
            version: 1,
            updated_ms: host::now_ms(),
            pull: Some(self.number),
            pull_ms: self.updated_ms,
            needs,
            approval: None,
            not_landed: None,
        }
    }
}

/// A pull request's required check, as its `get` tool answers.
#[derive(Debug, Deserialize)]
struct Check {
    project: String,
    pipeline: String,
    verdict: String,
}

/// Why `checks` don't let a commit land yet, if so.
fn waits(checks: &[Check]) -> Option<String> {
    let unmet: Vec<String> = checks
        .iter()
        .filter(|check| check.verdict != "passed")
        .map(|check| format!("{}/{}", check.project, check.pipeline))
        .collect();
    (!unmet.is_empty()).then(|| {
        format!(
            "{} hasn't passed. It can land once it has, and the approval stays.",
            unmet.join(", ")
        )
    })
}

pub fn entity(number: u32) -> EntityRef {
    EntityRef {
        kind: "pull".into(),
        id: number.to_string(),
    }
}

pub fn standing(ctx: &SlotContext) -> Standing {
    Standing {
        write: has_right(ctx, "write"),
        approver: may(ctx, APPROVE),
        browser: context::signed_in(ctx).as_deref() == Some("browser"),
    }
}

fn ask(ctx: &SlotContext, number: u32) -> Result<(Pull, Vec<Check>), Error> {
    let mut found = calls::call(
        PULLS,
        ctx.repo.as_deref(),
        "get",
        &json!({"number": number}),
    )?;
    // Left out for those who may not see builds. Pull requests looks at them again anyway.
    let checks = match found["checks"].take() {
        Value::Null => vec![],
        checks => decode(checks)?,
    };
    Ok((decode(found["pull"].take())?, checks))
}

pub fn read(ctx: &SlotContext, number: u32) -> Result<Pull, Error> {
    ask(ctx, number).map(|(pull, _)| pull)
}

/// Follows a pull request: each commit that a rule covers gets a review of its own, and the
/// people who may approve hear of it.
pub fn on_event(event: &Event) -> Result<(), Error> {
    let mut envelope = parse_json(&event.data)?;
    let pull: Pull = decode(envelope["data"].take())?;
    let current = store::of_pull(pull.number)?.filter(|review| review.state.active());
    if let Some(review) = &current {
        // A review that somebody's feedback started may be ahead of the events.
        let known = review.sha == pull.head_sha && pull.state != "closed";
        if known || pull.updated_ms < review.pull_ms {
            return Ok(());
        }
    }
    if !pull.under_way() {
        // The approval of what landed stays on record.
        return match current {
            Some(review) if pull.state == "closed" || review.state != State::Approved => {
                store::supersede(review)
            }
            _ => Ok(()),
        };
    }
    if let Some(review) = current {
        store::supersede(review)?;
    }
    // Without its commit yet, or no longer: another event follows.
    if !valid_sha(&pull.head_sha) {
        return Ok(());
    }
    let needs = match pull.needs() {
        Err(Error::NotFound(_)) => return Ok(()),
        needs => needs?,
    };
    if needs.is_some() {
        store::save(
            &pull.review(needs),
            "requested",
            None,
            String::new(),
            vec![],
        )?;
        store::ask_for_approval(&pull)?;
    }
    Ok(())
}

/// Comments, answers and verdicts on a pull request at the commit the author saw. An approval
/// that a rule asked for also lands it, if its checks have passed.
pub fn feedback(op: &str, input: Feedback, ctx: &SlotContext) -> Result<Review, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let number = input
        .pull
        .ok_or_else(|| Error::invalid("pull request required"))?;
    let (pull, checks) = ask(ctx, number)?;
    if !pull.under_way() {
        return Err(Error::conflict(format!("#{number} is {}", pull.state)));
    }
    if input.sha.as_deref() != Some(&pull.head_sha) {
        return Err(Error::conflict(format!(
            "#{number} has a new commit: look at it before you reply"
        )));
    }
    // Worked out again each time, because the rules may have changed since.
    let needs = pull.needs()?;
    let current = store::of_pull(number)?.filter(|review| review.state.active());
    let mut review = match current {
        Some(review) if review.sha == pull.head_sha => review,
        Some(review) => {
            store::supersede(review)?;
            pull.review(None)
        }
        None => pull.review(None),
    };
    review.needs = needs;
    review.apply(op, &input, &author, standing(ctx), host::now_ms())?;
    if op == "decide" && review.approval.is_some() {
        review.not_landed = land(ctx, &pull, &checks);
    }
    let action = input.decision.as_deref().unwrap_or(op);
    store::save(
        &review,
        action,
        Some(author),
        input.body.trim().into(),
        input.notes,
    )?;
    Ok(review)
}

/// Asks Pull requests to land what was approved. The gate is only asked once this call has
/// ended and the approval is stored. Says why it doesn't land, if so: the approval stays.
fn land(ctx: &SlotContext, pull: &Pull, checks: &[Check]) -> Option<String> {
    if let Some(reason) = waits(checks) {
        return Some(reason);
    }
    let call = |tool: &str, args: Value| calls::call(PULLS, ctx.repo.as_deref(), tool, &args);
    let landed = if pull.state == "draft" {
        call("ready", json!({"number": pull.number}))
    } else {
        Ok(Value::Null)
    }
    .and_then(|_| {
        call(
            "merge",
            json!({"number": pull.number, "expected_head": pull.head_sha}),
        )
    });
    landed.err().map(|error| match error {
        Error::Denied(_) => {
            "you may not land pull requests here. Somebody who may can land it now.".into()
        }
        Error::Unavailable(_) => {
            "Pull requests is busy. Land it from this page in a moment.".into()
        }
        error => error.to_string(),
    })
}

/// What a `ref.update` gate is asked about.
#[derive(Deserialize)]
struct Update {
    changes: Vec<Change>,
    via: Via,
}

#[derive(Deserialize)]
struct Change {
    #[serde(rename = "ref")]
    ref_name: String,
    old: Option<String>,
    new: Option<String>,
}

#[derive(Deserialize)]
struct Via {
    kind: String,
}

/// Why refs may not move, if so. It holds for everybody, the forge's administrators too.
pub fn gate(input: &str) -> Result<Option<String>, Error> {
    let update: Update = decode(parse_json(input)?)?;
    let main = format!("refs/heads/{DEFAULT_BRANCH}");
    let Some(change) = update.changes.iter().find(|change| change.ref_name == main) else {
        return Ok(None);
    };
    let rules = Rules::read();
    if rules.is_empty() {
        return Ok(None);
    }
    // The first commit of a repository has nothing to be compared with.
    let Some(old) = &change.old else {
        return Ok(None);
    };
    let Some(new) = &change.new else {
        return Ok(Some(format!(
            "{DEFAULT_BRANCH} has files that only change with an approval, so it can't be deleted"
        )));
    };
    if store::approved(new)? {
        return Ok(None);
    }
    // An update that isn't a push replays the commits on the branch, so it takes nothing out.
    let covered = if update.via.kind == "push" {
        rules.push(old, new)?
    } else {
        rules.change(old, new)?
    };
    if !covered.any() {
        return Ok(None);
    }
    let next = match store::pull_at(new)? {
        Some(number) => format!("Approve #{number} on its page, signed in with a browser."),
        None => "Push it to a branch and open a pull request.".into(),
    };
    Ok(Some(format!(
        "this needs an approval: {}. {next}",
        covered.text()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landing_waits_for_every_check() {
        let check = |verdict: &str| Check {
            project: "web".into(),
            pipeline: verdict.into(),
            verdict: verdict.into(),
        };
        assert_eq!(waits(&[]), None);
        assert_eq!(waits(&[check("passed")]), None);
        assert_eq!(
            waits(&[check("passed"), check("running"), check("missing")]).as_deref(),
            Some(
                "web/running, web/missing hasn't passed. It can land once it has, and the approval stays."
            )
        );
    }
}
