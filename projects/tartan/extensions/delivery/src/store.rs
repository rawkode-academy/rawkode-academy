//! An installation's event projections and ordered audit history.

use serde::{Deserialize, de::DeserializeOwned};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, SlotContext, effects, host, parse_json};

use crate::model::{Evidence, Issue, Outcome, Plan, Stage, Target, Who, Work};

const LATEST: &str = "NOT EXISTS (SELECT 1 FROM work newer
    WHERE newer.number=w.number AND newer.version>w.version)";

pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::invalid(e.to_string()))
}

fn snapshot(row: &Row) -> Result<Work, Error> {
    serde_json::from_str(row.text("snapshot").unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))
}

fn current(number: u32) -> Result<Option<Work>, Error> {
    sql::first(
        "SELECT snapshot FROM work WHERE number=? ORDER BY version DESC LIMIT 1",
        &params![number],
    )?
    .as_ref()
    .map(snapshot)
    .transpose()
}

pub fn read(number: u32) -> Result<Work, Error> {
    current(number)?.ok_or_else(|| Error::not_found("issue not received in this scope"))
}

fn append(work: &Work, activity: &Value, evidence_key: Option<String>) -> Result<(), Error> {
    sql::execute(
        "INSERT INTO work (number,version,open,rank,milestone,owner,blocked,shipped,snapshot,activity,evidence_key)
         VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        &params![work.number,work.version,work.open,work.rank(),&work.milestone,
            work.owner.as_ref().map(|o|o.account.as_str()),!work.blocker.is_empty(),
            work.shipped(),json!(work).to_string(),activity.to_string(),evidence_key],
    )?;
    Ok(())
}

/// A replayed issue never resets plans. Review snapshots are independent of issue ordering.
pub fn event(event: Event) -> Result<(), Error> {
    let envelope = parse_json(&event.data)?;
    let data = &envelope["data"];
    match event.kind.as_str() {
        "x.issues.tartan.rawkode.academy.issue.created"
        | "x.issues.tartan.rawkode.academy.issue.updated" => {
            let issue: Issue = decode(data.clone())?;
            let mut work = current(issue.number)?.unwrap_or_default();
            if work.sync(issue) {
                append(
                    &work,
                    &json!({
                        "action":"issue", "version":work.version, "at_ms":event.time_ms,
                        "open":work.open, "issue_version":work.issue_version,
                    }),
                    None,
                )?;
            }
        }
        "x.reviews.tartan.rawkode.academy.review.created"
        | "x.reviews.tartan.rawkode.academy.review.updated" => {
            if let (Some(number), Some(id), Some(version)) = (
                data["issue"].as_u64(),
                data["id"].as_str(),
                data["version"].as_u64(),
            ) {
                sql::execute(
                    "INSERT INTO linked_reviews (id,number,version,updated,snapshot)
                    VALUES (?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET
                    version=excluded.version,updated=excluded.updated,snapshot=excluded.snapshot
                    WHERE excluded.version>linked_reviews.version",
                    &params![id, number, version, event.time_ms, data.to_string()],
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    number: u32,
    version: u32,
    stage: Stage,
    outcome: Outcome,
    sha: String,
    url: String,
}

pub fn mutate(op: &str, args: Value, ctx: &SlotContext) -> Result<Value, Error> {
    let who = Who::of(ctx.viewer.as_ref())?;
    let mut activity = json!({"action":op,"actor":who,"at_ms":host::now_ms()});
    let mut key = None;
    let work = match op {
        "plan" => {
            let plan: Plan = decode(args)?;
            let mut work = read(plan.number)?;
            work.plan(plan)?;
            activity["plan"] =
                json!({"priority":work.priority,"milestone":work.milestone,"blocker":work.blocker});
            work
        }
        "claim" | "release" => {
            let target: Target = decode(args)?;
            let mut work = read(target.number)?;
            work.assign(target.version, &who, op == "claim")?;
            work
        }
        "report" => {
            let report: Report = decode(args)?;
            let mut work = read(report.number)?;
            let evidence = Evidence {
                sha: report.sha,
                stage: report.stage,
                outcome: report.outcome,
                url: report.url,
            };
            key = Some(evidence.key());
            // A lost response followed by a retry must not add a second deployment or overwrite
            // a newer one. A different result requires a different run URL.
            if let Some(row) = sql::first(
                "SELECT activity FROM work WHERE number=? AND evidence_key=?",
                &params![work.number, key.as_deref()],
            )? {
                let previous = parse_json(row.text("activity").unwrap_or_default())?;
                if previous["evidence"] == json!(evidence) {
                    return Ok(json!({"work":work,"changed":false}));
                }
                return Err(Error::conflict("this run already has a different result"));
            }
            activity["evidence"] = json!(evidence);
            work.record(report.version, evidence)?;
            work
        }
        _ => return Err(Error::not_found("delivery action")),
    };
    activity["version"] = json!(work.version);
    append(&work, &activity, key)?;
    let subject = EntityRef {
        kind: "issue".into(),
        id: work.number.to_string(),
    };
    let kind = if op == "report" {
        "run.reported"
    } else {
        "work.updated"
    };
    effects::emit(
        kind,
        Some(&subject),
        &json!({"number":work.number,"version":work.version,"activity":activity}),
    )?;
    Ok(json!({"work":work,"changed":true}))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub filter: Option<String>,
    pub milestone: Option<String>,
    pub before: Option<i64>,
}

pub fn queue(query: Filter, ctx: &SlotContext) -> Result<(Vec<Work>, Option<i64>), Error> {
    let mut owner = None;
    let condition = match query.filter.as_deref().unwrap_or("open") {
        "open" => "open=1",
        "unclaimed" => "open=1 AND owner IS NULL AND blocked=0",
        "blocked" => "open=1 AND blocked=1",
        "mine" => {
            owner = Some(Who::of(ctx.viewer.as_ref())?.account);
            "open=1 AND owner=?"
        }
        "shipped" => "shipped=1",
        "closed" => "open=0",
        _ => return Err(Error::invalid("unknown queue filter")),
    };
    let mut params = params![
        query.before.unwrap_or(i64::MAX),
        query.milestone.as_deref(),
        query.milestone.as_deref()
    ]
    .to_vec();
    if let Some(account) = owner {
        params.push(account.into());
    }
    let mut rows = sql::query(
        &format!(
            "SELECT snapshot FROM work w WHERE {LATEST}
          AND rank<? AND (? IS NULL OR milestone=?) AND {condition} ORDER BY rank DESC LIMIT 13"
        ),
        &params,
    )?;
    let more = rows.len() > 12;
    rows.truncate(12);
    let work = rows.iter().map(snapshot).collect::<Result<Vec<_>, _>>()?;
    let next = if more {
        work.last().map(|w| w.rank() as i64)
    } else {
        None
    };
    Ok((work, next))
}

pub fn summary() -> Result<Value, Error> {
    let row = sql::first(
        &format!(
            "SELECT SUM(open) AS active, SUM(open=1 AND blocked=1) AS blockers,
          SUM(open=1 AND owner IS NULL AND blocked=0) AS available, SUM(shipped) AS released
          FROM work w WHERE {LATEST}"
        ),
        &[],
    )?
    .ok_or_else(|| Error::internal("no work aggregate"))?;
    let count = |key| row.int(key).unwrap_or_default();
    Ok(json!({"open":count("active"),"blocked":count("blockers"),
        "unclaimed":count("available"),"shipped":count("released")}))
}

pub fn reviews(number: u32) -> Result<Vec<Value>, Error> {
    sql::query(
        "SELECT snapshot FROM linked_reviews WHERE number=? ORDER BY updated DESC,id LIMIT 8",
        &params![number],
    )?
    .iter()
    .map(|row| parse_json(row.text("snapshot").unwrap_or_default()))
    .collect()
}

pub fn history(number: u32, before: Option<u32>) -> Result<Vec<Value>, Error> {
    sql::query(
        "SELECT activity FROM work WHERE number=? AND version<? ORDER BY version DESC LIMIT 10",
        &params![number, before.unwrap_or(u32::MAX)],
    )?
    .iter()
    .map(|row| parse_json(row.text("activity").unwrap_or_default()))
    .collect()
}
