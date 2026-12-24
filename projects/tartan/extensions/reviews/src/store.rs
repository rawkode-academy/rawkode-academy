//! SQL and event handling for an installation. The actor serializes calls and deliveries.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, SlotContext, calls, effects, host, parse_json};

use crate::model::{Author, Feedback, Note, Request, Review, State, valid_sha};
use crate::pulls;

pub const ISSUES: &str = "issues.tartan.rawkode.academy";
const CURRENT: &str = "NOT EXISTS (SELECT 1 FROM review_entries newer
    WHERE newer.review_id = r.review_id AND newer.version > r.version)";

pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::invalid(e.to_string()))
}

fn snapshot(row: &Row) -> Result<Review, Error> {
    serde_json::from_str(row.text("snapshot").unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub version: u32,
    pub at_ms: u64,
    pub action: String,
    pub author: Option<Author>,
    pub body: String,
    /// The commit it is about. Entries from before pull requests had reviews don't say.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha: String,
    /// Comments and answers with a place, sent together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
}

pub fn save(
    review: &Review,
    action: &str,
    author: Option<Author>,
    body: String,
    notes: Vec<Note>,
) -> Result<(), Error> {
    let entry = Entry {
        version: review.version,
        at_ms: review.updated_ms,
        action: action.into(),
        author,
        body,
        sha: review.sha.clone(),
        notes,
    };
    let mut value = json!(review);
    sql::execute(
        "INSERT INTO review_entries (review_id,version,ref_name,sha,issue,reviewer,state,pull,snapshot,feedback)
         VALUES (?,?,?,?,?,?,?,?,?,?)",
        &params![
            &review.id,
            review.version,
            &review.ref_name,
            &review.sha,
            review.issue,
            review.reviewer.as_deref(),
            value["state"].as_str(),
            review.pull,
            value.to_string(),
            json!(entry).to_string()
        ],
    )?;
    // Inbox routing belongs to the event only. Neither the stored snapshot nor
    // the notification contains feedback text. The path comes from the host.
    let recipient = match action {
        "requested" | "withdraw" => review.reviewer.as_deref(),
        "approve" | "request_changes" => Some(review.requester.account.as_str()),
        // The author of a pull request hears of comments too: nobody else asked for them.
        "comment" if review.pull.is_some() => Some(review.requester.account.as_str()),
        _ => None,
    };
    if let Some(to) = recipient {
        value["notify"] = json!([to]);
        let summary = match action {
            "requested" => "requested your review",
            "withdraw" => "withdrew a review request",
            "approve" => "approved your change",
            "comment" => "commented on your change",
            _ => "requested changes",
        };
        value["summary"] = json!(format!("{summary} · {}", review.title));
    }
    effects::emit(
        if review.version == 1 {
            "review.created"
        } else {
            "review.updated"
        },
        Some(&match review.pull {
            Some(number) => pulls::entity(number),
            None => EntityRef {
                kind: "review".into(),
                id: review.id.clone(),
            },
        }),
        &value,
    )
}

/// Ends the review of a pull request: it has a new commit, or was closed.
pub fn supersede(mut review: Review) -> Result<(), Error> {
    if review.supersede("", host::now_ms()) {
        save(&review, "superseded", None, String::new(), vec![])?;
    }
    Ok(())
}

/// Tells the people who may approve that a pull request waits for them.
pub fn ask_for_approval(pull: &pulls::Pull) -> Result<(), Error> {
    effects::emit(
        "review.wanted",
        Some(&pulls::entity(pull.number)),
        &json!({
            "pull": pull.number,
            "sha": pull.head_sha,
            "notifyHolders": pulls::APPROVE,
            "summary": format!("Approve or send back · #{} {}", pull.number, pull.title),
        }),
    )
}

/// The current review of a pull request, ended or not.
pub fn of_pull(number: u32) -> Result<Option<Review>, Error> {
    sql::first(
        "SELECT snapshot FROM review_entries WHERE pull=? ORDER BY seq DESC LIMIT 1",
        &params![number],
    )?
    .as_ref()
    .map(snapshot)
    .transpose()
}

/// Everything said about a pull request, on every commit it had, newest first.
pub fn pull_history(number: u32) -> Result<Vec<Entry>, Error> {
    entries(&sql::query(
        "SELECT feedback FROM review_entries WHERE pull=? ORDER BY seq DESC LIMIT 200",
        &params![number],
    )?)
}

/// Whether the latest word on `sha`, in any review, is an approval that a rule asked for.
pub fn approved(sha: &str) -> Result<bool, Error> {
    let rows = sql::query(
        &format!(
            "SELECT snapshot FROM review_entries r WHERE {CURRENT} AND sha=? AND state='approved'"
        ),
        &params![sha],
    )?;
    for row in &rows {
        if snapshot(row)?.approval.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The pull request whose current review is of `sha`.
pub fn pull_at(sha: &str) -> Result<Option<u32>, Error> {
    Ok(sql::first(
        "SELECT pull FROM review_entries WHERE sha=? AND pull IS NOT NULL ORDER BY seq DESC LIMIT 1",
        &params![sha],
    )?
    .and_then(|row| row.int("pull"))
    .and_then(|number| number.try_into().ok()))
}

fn entries(rows: &[Row]) -> Result<Vec<Entry>, Error> {
    rows.iter()
        .map(|row| {
            serde_json::from_str(row.text("feedback").unwrap_or_default())
                .map_err(|e| Error::internal(e.to_string()))
        })
        .collect()
}

pub fn read(id: &str) -> Result<Review, Error> {
    let row = sql::first(
        "SELECT snapshot FROM review_entries WHERE review_id=? ORDER BY version DESC LIMIT 1",
        &params![id],
    )?
    .ok_or_else(|| Error::not_found("review"))?;
    snapshot(&row)
}

pub fn history(id: &str, before: Option<u32>) -> Result<Vec<Entry>, Error> {
    entries(&sql::query(
        "SELECT feedback FROM review_entries WHERE review_id=? AND version < ?
         ORDER BY version DESC LIMIT 12",
        &params![id, before.unwrap_or(u32::MAX)],
    )?)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub sha: Option<String>,
    pub issue: Option<u32>,
    pub before: Option<i64>,
    pub active: Option<bool>,
    pub reviewer: Option<String>,
}

pub fn list(filter: Filter) -> Result<(Vec<Review>, Option<i64>), Error> {
    let mut rows = sql::query(
        &format!(
            "SELECT seq,snapshot FROM review_entries r WHERE {CURRENT}
         AND (? IS NULL OR sha=?) AND (? IS NULL OR issue=?) AND (? IS NULL OR seq<?)
         AND (? IS NULL OR reviewer=?)
         AND (?=0 OR state NOT IN ('superseded','withdrawn')) ORDER BY seq DESC LIMIT 21"
        ),
        &params![
            filter.sha.as_deref(),
            filter.sha.as_deref(),
            filter.issue,
            filter.issue,
            filter.before,
            filter.before,
            filter.reviewer.as_deref(),
            filter.reviewer.as_deref(),
            filter.active.unwrap_or(false)
        ],
    )?;
    let more = rows.len() > 20;
    rows.truncate(20);
    let before = if more {
        rows.last().and_then(|row| row.int("seq"))
    } else {
        None
    };
    Ok((rows.iter().map(snapshot).collect::<Result<_, _>>()?, before))
}

pub fn pending() -> Result<i64, Error> {
    Ok(sql::first(
        &format!(
            "SELECT COUNT(*) AS n FROM review_entries r
        WHERE {CURRENT} AND state='pending'"
        ),
        &[],
    )?
    .and_then(|r| r.int("n"))
    .unwrap_or_default())
}

#[derive(Serialize)]
pub struct Head {
    pub ref_name: String,
    pub sha: String,
    pub seq: i64,
}

fn head(row: &Row) -> Result<Head, Error> {
    let missing = || Error::internal("incomplete branch head");
    Ok(Head {
        ref_name: row.text("ref_name").ok_or_else(missing)?.to_owned(),
        sha: row.text("sha").ok_or_else(missing)?.to_owned(),
        seq: row.int("seq").ok_or_else(missing)?,
    })
}

/// A branch picker for project and repository installations, by most recent push.
pub fn heads(before: Option<i64>) -> Result<(Vec<Head>, Option<i64>), Error> {
    let mut rows = sql::query(
        "SELECT ref_name,sha,seq FROM branch_heads WHERE sha<>'' AND (? IS NULL OR seq<?)
         ORDER BY seq DESC LIMIT 21",
        &params![before, before],
    )?;
    let more = rows.len() > 20;
    rows.truncate(20);
    let heads = rows.iter().map(head).collect::<Result<Vec<_>, _>>()?;
    let next = heads.last().filter(|_| more).map(|h| h.seq);
    Ok((heads, next))
}

/// The repository log sequence identifies the exact tip selected in the picker.
pub fn selected(seq: i64) -> Result<Option<Head>, Error> {
    sql::first(
        "SELECT ref_name,sha,seq FROM branch_heads WHERE seq=? AND sha<>''",
        &params![seq],
    )?
    .as_ref()
    .map(head)
    .transpose()
}

/// Branches the forge observed pointing at this exact commit. No caller-supplied branch
/// can authorize a request without the matching event.
pub fn branches(sha: &str) -> Result<Vec<String>, Error> {
    if !valid_sha(sha) {
        return Err(Error::invalid("full commit id required"));
    }
    Ok(sql::query(
        "SELECT ref_name FROM branch_heads WHERE sha=? ORDER BY ref_name LIMIT 50",
        &params![sha],
    )?
    .iter()
    .filter_map(|r| r.text("ref_name").map(str::to_owned))
    .collect())
}

/// The review that somebody asked for on a branch. Those of pull requests follow the pull
/// request instead.
fn active(branch: &str) -> Result<Option<Review>, Error> {
    sql::first(
        &format!(
            "SELECT snapshot FROM review_entries r WHERE {CURRENT}
            AND ref_name=? AND pull IS NULL AND state NOT IN ('withdrawn','superseded') LIMIT 1"
        ),
        &params![branch],
    )?
    .as_ref()
    .map(snapshot)
    .transpose()
}

fn require_head(name: &str, sha: &str) -> Result<(), Error> {
    if sql::first(
        "SELECT 1 AS present FROM branch_heads WHERE ref_name=? AND sha=?",
        &params![name, sha],
    )?
    .is_none()
    {
        return Err(Error::conflict(
            "the branch no longer points to this commit or the push has not arrived",
        ));
    }
    Ok(())
}

pub fn request(input: Request, ctx: &SlotContext) -> Result<Review, Error> {
    let requester = Author::of(ctx.viewer.as_ref())?;
    input.validate(&requester)?;
    require_head(&input.ref_name, &input.sha)?;
    if let Some(existing) = active(&input.ref_name)? {
        return Err(Error::conflict(format!(
            "this branch already has review {}",
            existing.id
        )));
    }
    if let Some(number) = input.issue {
        calls::call(
            ISSUES,
            ctx.repo.as_deref(),
            "get",
            &json!({"number":number}),
        )?;
    }
    let review = Review {
        id: host::ulid(),
        ref_name: input.ref_name,
        sha: input.sha,
        title: input.title.trim().into(),
        issue: input.issue,
        reviewer: input.reviewer,
        requester: requester.clone(),
        state: State::Pending,
        version: 1,
        updated_ms: host::now_ms(),
        pull: None,
        pull_ms: 0,
        needs: None,
        approval: None,
        not_landed: None,
    };
    save(&review, "requested", Some(requester), String::new(), vec![])?;
    Ok(review)
}

pub fn feedback(op: &str, input: Feedback, ctx: &SlotContext) -> Result<Review, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut review = read(&input.id)?;
    if review.pull.is_some() {
        return Err(Error::invalid(
            "name the pull request and its commit instead of the review",
        ));
    }
    require_head(&review.ref_name, &review.sha)?;
    review.apply(op, &input, &author, pulls::standing(ctx), host::now_ms())?;
    let action = input.decision.as_deref().unwrap_or(op);
    save(
        &review,
        action,
        Some(author),
        input.body.trim().into(),
        input.notes,
    )?;
    Ok(review)
}

pub fn on_event(event: Event) -> Result<(), Error> {
    if event.kind.starts_with(pulls::EVENTS) {
        return pulls::on_event(&event);
    }
    if event.kind != "ref.updated" {
        return Ok(());
    }
    let data = parse_json(&event.data)?;
    let Some(branch) = data["ref_name"]
        .as_str()
        .filter(|s| s.starts_with("refs/heads/") && s.len() <= 512)
    else {
        return Ok(());
    };
    let tip = match data["new"].as_str() {
        Some(sha) if valid_sha(sha) && data["action"] != "delete" => sha,
        _ => "",
    };
    // Keep a tombstone for a deleted ref, so delayed updates cannot revive its reviews.
    sql::execute(
        "INSERT INTO branch_heads (ref_name,sha,seq) VALUES (?,?,?)
         ON CONFLICT (ref_name) DO UPDATE SET sha=excluded.sha,seq=excluded.seq
         WHERE excluded.seq > branch_heads.seq",
        &params![branch, tip, event.seq],
    )?;
    if sql::first(
        "SELECT 1 AS current FROM branch_heads WHERE ref_name=? AND seq=?",
        &params![branch, event.seq],
    )?
    .is_some()
        && let Some(mut review) = active(branch)?
        && review.supersede(tip, event.time_ms)
    {
        save(&review, "superseded", None, String::new(), vec![])?;
    }
    Ok(())
}
