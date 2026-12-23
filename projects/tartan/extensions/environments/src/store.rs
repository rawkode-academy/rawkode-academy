//! What is kept: attempts as the ledger reports them, and people's decisions.

use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, effects, host, parse_json};

use crate::model::{self, Answer, Attempt, Report, Start, Verdict};

/// The ledger's source prefix: only the forge's own CI ledger reports runs.
const LEDGER: &str = "ci_ledger:";

/// The event a decision emits, so open pages show it.
pub const DECIDED: &str = "environment.decided";

pub fn on_event(event: &Event) -> Result<(), Error> {
    if !event.source.starts_with(LEDGER) {
        return Ok(());
    }
    let report: Report = serde_json::from_value(parse_json(&event.data)?)
        .map_err(|e| Error::invalid(e.to_string()))?;
    for attempt in report.in_environments() {
        sql::execute(
            "INSERT INTO attempts (attempt_id,run_id,seq,environment,project,pipeline,state,
               created_ms,completed_ms,attempt) VALUES (?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT (attempt_id) DO UPDATE SET seq=excluded.seq,
               environment=excluded.environment,state=excluded.state,
               completed_ms=excluded.completed_ms,attempt=excluded.attempt
             WHERE excluded.seq > attempts.seq",
            &params![
                &attempt.attempt_id,
                &attempt.run_id,
                event.seq,
                &attempt.environment,
                &attempt.project,
                &attempt.pipeline,
                &attempt.state,
                attempt.created_ms,
                attempt.completed_ms,
                json!(attempt).to_string()
            ],
        )?;
    }
    Ok(())
}

fn verdict_in(row: &Row) -> Option<Verdict> {
    Some(Verdict {
        approved: row.int("approved")? != 0,
        account: row.text("account")?.to_owned(),
        at_ms: row.int("at_ms")?,
    })
}

fn verdict(attempt_id: &str) -> Result<Option<Verdict>, Error> {
    Ok(sql::first(
        "SELECT approved,account,at_ms FROM decisions WHERE attempt_id=?",
        &params![attempt_id],
    )?
    .as_ref()
    .and_then(verdict_in))
}

/// The answer to `ci.start`.
pub fn gate(input: &str) -> Result<Answer, Error> {
    let start: Start =
        serde_json::from_value(parse_json(input)?).map_err(|e| Error::invalid(e.to_string()))?;
    let environments = match model::configured(&host::config()) {
        Ok(environments) => environments,
        Err(problem) => {
            return Ok(Answer::Wait(format!(
                "the environments' settings are not valid: {problem}"
            )));
        }
    };
    let verdict = verdict(&start.run.attempt_id)?;
    Ok(model::decide(&environments, &start, verdict.as_ref()))
}

/// An attempt and what was decided about it.
pub struct Listed {
    pub attempt: Attempt,
    pub verdict: Option<Verdict>,
}

impl Listed {
    /// Whether it waits for somebody to approve it.
    pub fn undecided(&self) -> bool {
        self.attempt.state == "queued" && self.verdict.is_none()
    }

    pub fn json(&self) -> Value {
        let mut out = json!(self.attempt);
        out["decision"] = json!(self.verdict);
        out
    }
}

fn listed(rows: &[Row]) -> Result<Vec<Listed>, Error> {
    rows.iter()
        .map(|row| {
            Ok(Listed {
                attempt: serde_json::from_str(row.text("attempt").unwrap_or_default())
                    .map_err(|e| Error::internal(e.to_string()))?,
                verdict: verdict_in(row),
            })
        })
        .collect()
}

/// The newest attempts in `environment`, or in all of them.
pub fn newest(environment: Option<&str>, limit: i64) -> Result<Vec<Listed>, Error> {
    listed(&sql::query(
        "SELECT a.attempt,d.approved,d.account,d.at_ms
         FROM attempts AS a LEFT JOIN decisions AS d ON d.attempt_id=a.attempt_id
         WHERE ?1 IS NULL OR a.environment=?1
         ORDER BY a.created_ms DESC,a.attempt_id DESC LIMIT ?2",
        &params![environment, limit],
    )?)
}

/// The attempts of `environment` that have not started.
pub fn waiting(environment: &str) -> Result<Vec<Listed>, Error> {
    listed(&sql::query(
        "SELECT a.attempt,d.approved,d.account,d.at_ms
         FROM attempts AS a LEFT JOIN decisions AS d ON d.attempt_id=a.attempt_id
         WHERE a.environment=? AND a.state='queued'
         ORDER BY a.created_ms,a.attempt_id LIMIT 100",
        &params![environment],
    )?)
}

/// The last attempt of each pipeline that passed in `environment`: what is live there.
pub fn live(environment: &str) -> Result<Vec<Listed>, Error> {
    listed(&sql::query(
        "SELECT attempt,approved,account,at_ms FROM (
           SELECT a.attempt,a.project,a.pipeline,d.approved,d.account,d.at_ms,
             ROW_NUMBER() OVER (PARTITION BY a.project,a.pipeline
               ORDER BY a.completed_ms DESC,a.attempt_id DESC) AS place
           FROM attempts AS a LEFT JOIN decisions AS d ON d.attempt_id=a.attempt_id
           WHERE a.environment=? AND a.state='passed')
         WHERE place=1 ORDER BY project,pipeline LIMIT 200",
        &params![environment],
    )?)
}

/// Records what `account` decided about an attempt that waits. The first decision stands.
pub fn decide(attempt_id: &str, approved: bool, account: &str) -> Result<Attempt, Error> {
    let row = sql::first(
        "SELECT attempt FROM attempts WHERE attempt_id=? AND state='queued'",
        &params![attempt_id],
    )?
    .ok_or_else(|| Error::conflict("this run no longer waits"))?;
    let attempt: Attempt = serde_json::from_str(row.text("attempt").unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))?;
    let guarded = model::configured(&host::config())
        .map_err(Error::conflict)?
        .get(&attempt.environment)
        .is_some_and(|environment| environment.approval);
    if !guarded {
        return Err(Error::conflict("this environment needs no approval"));
    }
    let kept = sql::execute(
        "INSERT OR IGNORE INTO decisions (attempt_id,approved,account,at_ms) VALUES (?,?,?,?)",
        &params![
            attempt_id,
            i64::from(approved),
            account,
            i64::try_from(host::now_ms()).unwrap_or(i64::MAX)
        ],
    )?;
    if kept == 0 {
        return Err(Error::conflict("somebody decided about this run already"));
    }
    effects::emit(
        DECIDED,
        Some(&EntityRef {
            kind: "run".into(),
            id: attempt.run_id.clone(),
        }),
        &json!({
            "environment": attempt.environment,
            "attempt_id": attempt_id,
            "approved": approved,
            "account": account,
        }),
    )?;
    Ok(attempt)
}

/// Every environment something asked for.
pub fn names() -> Result<Vec<String>, Error> {
    Ok(sql::query(
        "SELECT DISTINCT environment FROM attempts ORDER BY environment LIMIT 100",
        &[],
    )?
    .iter()
    .filter_map(|row| row.text("environment").map(str::to_owned))
    .collect())
}
