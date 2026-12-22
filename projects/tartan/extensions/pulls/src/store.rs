//! SQL, Git and event handling for an installation. The actor serializes calls and deliveries.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tartan_ext::git::{self, UpdateRequest};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, SlotContext, effects, host, parse_json};

use crate::checks;
use crate::model::{
    Author, Drafted, Edit, Merge, Open, Problem, Pull, Settings, State, Tips, heads,
};

const ACTIVE: &str = "state IN ('draft','open','merging')";
const PAGE: u32 = 30;
/// The timer that looks whether pull requests landed by a push.
const LANDED: &str = "landed";
/// Pull requests one run of that timer looks at.
const LANDED_BATCH: u32 = 10;

pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::invalid(e.to_string()))
}

pub fn settings() -> Settings {
    let mut settings: Settings = serde_json::from_value(host::config()).unwrap_or_default();
    if settings.strategies.is_empty() {
        settings.strategies = Settings::default().strategies;
    }
    settings
}

fn pull(row: &Row) -> Result<Pull, Error> {
    serde_json::from_str(row.text("snapshot").unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))
}

pub fn read(number: u32) -> Result<Pull, Error> {
    let row = sql::first(
        "SELECT snapshot FROM pulls WHERE number=?",
        &params![number],
    )?
    .ok_or_else(|| Error::not_found(format!("pull request #{number}")))?;
    pull(&row)
}

/// One thing that happened.
#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub at_ms: u64,
    pub author: Option<Author>,
    pub action: String,
    pub detail: Value,
}

pub fn history(number: u32) -> Result<Vec<Entry>, Error> {
    let rows = sql::query(
        "SELECT at_ms,author,action,detail FROM
         (SELECT * FROM entries WHERE number=? ORDER BY seq DESC LIMIT 200) ORDER BY seq",
        &params![number],
    )?;
    rows.iter()
        .map(|row| {
            Ok(Entry {
                at_ms: row
                    .int("at_ms")
                    .and_then(|n| n.try_into().ok())
                    .unwrap_or(0),
                author: row
                    .text("author")
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(|e| Error::internal(e.to_string()))?,
                action: row.text("action").unwrap_or_default().to_owned(),
                detail: parse_json(row.text("detail").unwrap_or("null"))?,
            })
        })
        .collect()
}

/// Stores `pull` after `action` and tells subscribers, and its author unless they did it.
fn save(pull: &Pull, action: &str, author: Option<&Author>, detail: Value) -> Result<(), Error> {
    sql::execute(
        "UPDATE pulls SET state=?,base=?,head=?,updated_ms=?,snapshot=? WHERE number=?",
        &params![
            pull.state.as_str(),
            &pull.base,
            &pull.head,
            pull.updated_ms,
            json!(pull).to_string(),
            pull.number
        ],
    )?;
    record(pull, action, author, detail)
}

fn record(pull: &Pull, action: &str, author: Option<&Author>, detail: Value) -> Result<(), Error> {
    sql::execute(
        "INSERT INTO entries (number,at_ms,author,action,detail) VALUES (?,?,?,?,?)",
        &params![
            pull.number,
            pull.updated_ms,
            author.map(|a| json!(a).to_string()).as_deref(),
            action,
            detail.to_string()
        ],
    )?;
    let mut data = json!(pull);
    data["action"] = json!(action);
    data["by"] = json!(author);
    let verb = match action {
        "merging" => Some("is landing"),
        "closed" => Some("closed"),
        "ready" => Some("marked ready"),
        _ => None,
    };
    if let Some(verb) = verb {
        data["notify"] = json!([pull.author.account]);
        data["summary"] = json!(format!("{verb} · #{} {}", pull.number, pull.title));
    }
    effects::emit(
        if action == "opened" {
            "pull.created"
        } else {
            "pull.updated"
        },
        Some(&EntityRef {
            kind: "pull".into(),
            id: pull.number.to_string(),
        }),
        &data,
    )
}

fn tip(branch: &str) -> Result<String, Error> {
    git::resolve(&heads(branch))?
        .ok_or_else(|| Error::not_found(format!("there is no branch {branch}")))
}

pub fn open(input: Open, ctx: &SlotContext) -> Result<Pull, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let base = input
        .base
        .clone()
        .filter(|base| !base.trim().is_empty())
        .unwrap_or_else(|| settings().base);
    if let Some(row) = sql::first(
        &format!("SELECT snapshot FROM pulls WHERE base=? AND head=? AND {ACTIVE}"),
        &params![&base, &input.head],
    )? {
        let opened = pull(&row)?;
        // Asked again, because the first answer was lost.
        if opened.author == author
            && opened.title == input.title.trim()
            && opened.body == input.body.trim()
        {
            return Ok(opened);
        }
        return Err(Error::conflict(format!(
            "#{} is already open for these branches",
            opened.number
        )));
    }
    let tips = Tips {
        base: tip(&base)?,
        head: tip(&input.head)?,
    };
    let mut pull = input.pull(base, tips, author.clone(), host::now_ms())?;
    let row = sql::first(
        "INSERT INTO pulls (state,base,head,updated_ms,snapshot) VALUES (?,?,?,?,'')
         RETURNING number",
        &params![pull.state.as_str(), &pull.base, &pull.head, pull.updated_ms],
    )?;
    pull.number = row
        .and_then(|row| row.int("number"))
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| Error::internal("no number for the pull request"))?;
    save(
        &pull,
        "opened",
        Some(&author),
        json!({"sha": pull.head_sha}),
    )?;
    Ok(pull)
}

pub fn edit(input: Edit, ctx: &SlotContext) -> Result<Pull, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut pull = read(input.number)?;
    let before = pull.title.clone();
    if pull.edit(&input)? {
        pull.updated_ms = host::now_ms();
        let detail = if before == pull.title {
            Value::Null
        } else {
            json!({"from": before})
        };
        save(&pull, "edited", Some(&author), detail)?;
    }
    Ok(pull)
}

pub fn step(op: &str, number: u32, ctx: &SlotContext) -> Result<Pull, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut pull = read(number)?;
    pull.step(op)?;
    if op == "reopen" {
        pull.head_sha = tip(&pull.head)?;
        tip(&pull.base)?;
        if sql::first(
            &format!("SELECT 1 AS found FROM pulls WHERE base=? AND head=? AND {ACTIVE}"),
            &params![&pull.base, &pull.head],
        )?
        .is_some()
        {
            return Err(Error::conflict(
                "another pull request is open for these branches",
            ));
        }
    }
    pull.updated_ms = host::now_ms();
    let action = match op {
        "close" => "closed",
        "reopen" => "reopened",
        other => other,
    };
    save(&pull, action, Some(&author), Value::Null)?;
    Ok(pull)
}

/// Asks the host to land it. The answer is a `git.updated` event.
pub fn merge(input: Merge, ctx: &SlotContext) -> Result<Pull, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut pull = read(input.number)?;
    let now = host::now_ms();
    pull.mergeable(now)?;
    let settings = settings();
    let strategy = input.strategy.unwrap_or(settings.strategies[0]);
    if !settings.strategies.contains(&strategy) {
        return Err(Error::invalid(format!(
            "this repository does not use {}",
            strategy.as_str()
        )));
    }
    let head = tip(&pull.head)?;
    // Land only what the caller saw, or what the pull request shows when they do not say.
    if input.expected_head.as_deref().unwrap_or(&pull.head_sha) != head {
        return Err(Error::conflict(format!(
            "{} moved to {}: look at it again",
            pull.head,
            &head[..10]
        )));
    }
    pull.head_sha.clone_from(&head);
    if let Some(message) = checks::refusal(&checks::of(&pull, &settings)?) {
        return Err(Error::conflict(message));
    }
    let base = tip(&pull.base)?;
    let job = format!("{}:{}", pull.number, host::ulid());
    git::update(&UpdateRequest {
        job: job.clone(),
        target: heads(&pull.base),
        expected_target: base,
        source: heads(&pull.head),
        expected_source: head,
        strategy: strategy.of_host(),
        message: (strategy == crate::model::Strategy::Squash).then(|| {
            input
                .message
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| pull.squash_message())
        }),
        delete_source: input.delete_branch.unwrap_or(settings.delete_branch)
            && !settings.protects(&pull.head),
    })?;
    pull.state = State::Merging;
    pull.job = Some(job);
    pull.problem = None;
    pull.merged_by = Some(author.clone());
    pull.updated_ms = now;
    save(
        &pull,
        "merging",
        Some(&author),
        json!({"strategy": strategy.as_str()}),
    )?;
    Ok(pull)
}

/// A page of pull requests, newest first, each with what a list shows.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub state: Option<String>,
    pub head: Option<String>,
    pub sha: Option<String>,
    pub before: Option<u32>,
}

pub fn list(filter: &Filter) -> Result<(Vec<Pull>, Option<u32>), Error> {
    let which = match filter.state.as_deref() {
        None | Some("open") => ACTIVE,
        Some("merged") => "state='merged'",
        Some("closed") => "state='closed'",
        Some("all") => "1",
        Some(other) => return Err(Error::invalid(format!("no state {other}"))),
    };
    let mut rows = sql::query(
        &format!(
            "SELECT snapshot FROM pulls WHERE {which} AND (? IS NULL OR number<?)
             AND (? IS NULL OR head=?)
             AND (? IS NULL OR json_extract(snapshot,'$.head_sha')=?)
             ORDER BY number DESC LIMIT ?"
        ),
        &params![
            filter.before,
            filter.before,
            filter.head.as_deref(),
            filter.head.as_deref(),
            filter.sha.as_deref(),
            filter.sha.as_deref(),
            PAGE + 1
        ],
    )?;
    let more = rows.len() > PAGE as usize;
    rows.truncate(PAGE as usize);
    let pulls = rows.iter().map(pull).collect::<Result<Vec<_>, _>>()?;
    let next = pulls.last().filter(|_| more).map(|pull| pull.number);
    Ok((pulls, next))
}

pub fn open_count() -> Result<i64, Error> {
    Ok(sql::first(
        &format!("SELECT COUNT(*) AS n FROM pulls WHERE {ACTIVE}"),
        &[],
    )?
    .and_then(|row| row.int("n"))
    .unwrap_or_default())
}

/// Branches without an open pull request, most recently pushed first.
pub fn candidates(base: &str) -> Result<Vec<String>, Error> {
    Ok(sql::query(
        &format!(
            "SELECT substr(ref_name,12) AS name FROM branch_heads
             WHERE sha<>'' AND name<>? AND name NOT IN (SELECT head FROM pulls WHERE {ACTIVE})
             ORDER BY seq DESC LIMIT 50"
        ),
        &params![base],
    )?
    .iter()
    .filter_map(|row| row.text("name").map(str::to_owned))
    .collect())
}

fn active(column: &str, branch: &str) -> Result<Vec<Pull>, Error> {
    sql::query(
        &format!("SELECT snapshot FROM pulls WHERE {column}=? AND {ACTIVE}"),
        &params![branch],
    )?
    .iter()
    .map(pull)
    .collect()
}

pub fn on_event(event: &Event) -> Result<(), Error> {
    let data = parse_json(&event.data)?;
    match event.kind.as_str() {
        "ref.updated" => branch_moved(event, &data),
        "git.updated" => answered(event, &data),
        "ci.run.updated" => checks::on_run(event),
        "pull.drafted" => import(decode(data)?, event.time_ms),
        _ => Ok(()),
    }
}

/// Takes over a draft that the forge kept before this extension did, with its number.
fn import(drafted: Drafted, announced_ms: u64) -> Result<(), Error> {
    let mut pull = drafted.pull(announced_ms);
    let taken = sql::execute(
        "INSERT INTO pulls (number,state,base,head,updated_ms,snapshot) VALUES (?,?,?,?,?,'')
         ON CONFLICT DO NOTHING",
        &params![
            pull.number,
            pull.state.as_str(),
            &pull.base,
            &pull.head,
            pull.updated_ms
        ],
    )?;
    if taken == 0 {
        return Ok(());
    }
    let author = pull.author.clone();
    let detail = json!({"sha": pull.head_sha});
    save(&pull, "opened", Some(&author), detail)?;
    // It was a snapshot: catch up with what became of its branch since.
    if landed(&mut pull)? {
        return Ok(());
    }
    pull.updated_ms = announced_ms;
    match git::resolve(&heads(&pull.head))? {
        None => {
            pull.state = State::Closed;
            save(&pull, "branch_deleted", None, Value::Null)
        }
        Some(sha) if sha != pull.head_sha => {
            let from = std::mem::replace(&mut pull.head_sha, sha.clone());
            save(&pull, "pushed", None, json!({"from": from, "to": sha}))?;
            landed(&mut pull).map(|_| ())
        }
        Some(_) => Ok(()),
    }
}

fn branch_moved(event: &Event, data: &Value) -> Result<(), Error> {
    let Some(branch) = data["ref_name"]
        .as_str()
        .and_then(|name| name.strip_prefix("refs/heads/"))
        .filter(|name| name.len() <= 512)
    else {
        return Ok(());
    };
    let gone = data["action"] == "delete";
    let sha = data["new"].as_str().filter(|_| !gone).unwrap_or_default();
    let changed = sql::execute(
        "INSERT INTO branch_heads (ref_name,sha,seq) VALUES (?,?,?)
         ON CONFLICT (ref_name) DO UPDATE SET sha=excluded.sha,seq=excluded.seq
         WHERE excluded.seq > branch_heads.seq",
        &params![heads(branch), sha, event.seq],
    )?;
    if changed == 0 {
        return Ok(());
    }
    if gone {
        sql::execute(
            "DELETE FROM checks WHERE ref_name=?",
            &params![heads(branch)],
        )?;
    }
    for mut pull in active("head", branch)? {
        // While it lands, the host's answer says what became of the branch. An event from
        // before the pull request was opened says nothing about it.
        if pull.state == State::Merging || event.time_ms < pull.created_ms || pull.head_sha == sha {
            continue;
        }
        pull.updated_ms = event.time_ms;
        pull.problem = None;
        if gone && !landed(&mut pull)? {
            pull.state = State::Closed;
            save(&pull, "branch_deleted", None, Value::Null)?;
        } else if !gone {
            let from = std::mem::replace(&mut pull.head_sha, sha.to_owned());
            save(&pull, "pushed", None, json!({"from": from, "to": sha}))?;
        }
    }
    if !gone
        && sql::execute(
            &format!("UPDATE pulls SET unchecked=1 WHERE base=? AND {ACTIVE}"),
            &params![branch],
        )? > 0
    {
        effects::set_timer(LANDED, host::now_ms());
    }
    Ok(())
}

/// Marks pull requests as landed whose head a push put on their base.
pub fn on_timer(key: &str) -> Result<(), Error> {
    if key != LANDED {
        return Ok(());
    }
    let rows = sql::query(
        &format!(
            "SELECT snapshot FROM pulls WHERE unchecked=1 AND {ACTIVE} ORDER BY number LIMIT ?"
        ),
        &params![LANDED_BATCH],
    )?;
    for row in &rows {
        let mut pull = pull(row)?;
        sql::execute(
            "UPDATE pulls SET unchecked=0 WHERE number=?",
            &params![pull.number],
        )?;
        if pull.state == State::Merging {
            continue;
        }
        landed(&mut pull)?;
    }
    if rows.len() == LANDED_BATCH as usize {
        effects::set_timer(LANDED, host::now_ms());
    }
    Ok(())
}

/// Whether a push put the head on the base, in which case it is now merged. The Git host may no
/// longer have the head: that counts as no, and the next push to the base asks again.
fn landed(pull: &mut Pull) -> Result<bool, Error> {
    let Ok(Some(base)) = git::resolve(&heads(&pull.base)) else {
        return Ok(false);
    };
    if !git::is_ancestor(&pull.head_sha, &base).unwrap_or(false) {
        return Ok(false);
    }
    pull.state = State::Merged;
    pull.merged_sha = Some(pull.head_sha.clone());
    pull.problem = None;
    pull.updated_ms = host::now_ms();
    save(pull, "merged", None, json!({"to": pull.head_sha}))?;
    retarget(pull)?;
    Ok(true)
}

/// Pull requests stacked on a branch that landed now target what it landed on.
fn retarget(landed: &Pull) -> Result<(), Error> {
    for mut pull in active("base", &landed.head)? {
        let taken = sql::first(
            &format!("SELECT 1 AS found FROM pulls WHERE base=? AND head=? AND {ACTIVE}"),
            &params![&landed.base, &pull.head],
        )?;
        if taken.is_some() || pull.state == State::Merging || pull.head == landed.base {
            continue;
        }
        let from = std::mem::replace(&mut pull.base, landed.base.clone());
        pull.updated_ms = landed.updated_ms;
        save(
            &pull,
            "retargeted",
            None,
            json!({"from": from, "to": pull.base, "number": landed.number}),
        )?;
    }
    Ok(())
}

/// The host's answer to [`merge`]. It may be for a merge asked for again since.
fn answered(event: &Event, data: &Value) -> Result<(), Error> {
    let Some(job) = data["job"].as_str() else {
        return Ok(());
    };
    let Some(number) = job.split(':').next().and_then(|n| n.parse().ok()) else {
        return Ok(());
    };
    let mut pull = read(number)?;
    if pull.job.as_deref() != Some(job) {
        return Ok(());
    }
    pull.job = None;
    pull.updated_ms = event.time_ms;
    if data["ok"] == true {
        pull.state = State::Merged;
        pull.base_sha = data["from"].as_str().unwrap_or(&pull.base_sha).to_owned();
        pull.merged_sha = data["to"].as_str().map(str::to_owned);
        let author = pull.merged_by.clone();
        save(
            &pull,
            "merged",
            author.as_ref(),
            json!({"to": pull.merged_sha, "branchDeleted": data["sourceDeleted"]}),
        )?;
        retarget(&pull)
    } else {
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        let problem = Problem {
            code: text("code"),
            message: text("message"),
        };
        pull.state = State::Open;
        pull.merged_by = None;
        pull.problem = Some(problem.clone());
        // A push that arrived while it was landing was left for now.
        match git::resolve(&heads(&pull.head))? {
            Some(head) => pull.head_sha = head,
            None => pull.state = State::Closed,
        }
        save(&pull, "merge_failed", None, json!(problem))
    }
}
