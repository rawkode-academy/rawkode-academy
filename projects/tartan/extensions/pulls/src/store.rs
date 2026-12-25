//! SQL, Git and event handling for an installation. The actor serializes calls and deliveries.

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tartan_ext::git::{self, ApproveRequest, FetchRequest, UpdateRequest};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, SlotContext, effects, host, may, parse_json};

use crate::checks;
use crate::model::{
    Approval, Approve, Asked, Author, Drafted, Edit, Fetching, Merge, Open, Problem, Pull,
    Settings, State, Tips, heads,
};

const ACTIVE: &str = "state IN ('draft','open','merging')";
const PAGE: u32 = 30;
/// The timer that looks whether pull requests landed by a push.
const LANDED: &str = "landed";
/// Pull requests one run of that timer looks at.
const LANDED_BATCH: u32 = 10;
/// Pull requests from other repositories that someone who may not write can have open.
const PROPOSALS_EACH: i64 = 10;

pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::invalid(e.to_string()))
}

/// Only the host supplies this capability. Older hosts omit it.
pub fn agent_notes(ctx: &SlotContext) -> bool {
    ctx.extra
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .is_some_and(|extra| extra["agentNotes"] == true)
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

/// History views are capped. Always look up the first opening independently.
pub fn opening_client(number: u32) -> Result<Option<String>, Error> {
    let Some(row) = sql::first(
        "SELECT detail FROM entries WHERE number=? AND action='opened' ORDER BY seq LIMIT 1",
        &params![number],
    )?
    else {
        return Ok(None);
    };
    let detail: Value = parse_json(row.text("detail").unwrap_or("null"))?;
    match detail["sha"].as_str() {
        Some(sha) => git::opening_client(sha, number),
        None => Ok(None),
    }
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

/// Whether the caller may change `pull`: whoever manages them all, and its author.
pub fn may_change(pull: &Pull, ctx: &SlotContext) -> bool {
    may(ctx, "manage")
        || (pull.source.is_some() || may(ctx, "open"))
            && Author::of(ctx.viewer.as_ref()).is_ok_and(|who| who.account == pull.author.account)
}

/// Reads a pull request that the caller is about to change.
fn own(number: u32, ctx: &SlotContext) -> Result<Pull, Error> {
    let pull = read(number)?;
    if !may_change(&pull, ctx) {
        return Err(Error::denied(format!(
            "#{number} is somebody else's: changing it needs pulls.manage"
        )));
    }
    Ok(pull)
}

/// Asks the host for the branch of another repository. The answer is a `git.fetched` event.
fn fetch(pull: &mut Pull, now: u64) -> Result<(), Error> {
    let target = pull.head_ref();
    let onto = heads(&pull.base);
    let job = format!("{}:{}", pull.number, host::ulid());
    let Some(source) = &mut pull.source else {
        return Err(Error::invalid(format!(
            "#{} follows its branch by itself",
            pull.number
        )));
    };
    git::fetch(&FetchRequest {
        job: job.clone(),
        url: source.url.clone(),
        branch: heads(&source.branch),
        target,
        onto,
    })?;
    source.fetching = Some(Fetching { job, at_ms: now });
    pull.problem = None;
    Ok(())
}

/// Fetches a pull request's branch from the other repository again.
pub fn update(number: u32, ctx: &SlotContext) -> Result<Pull, Error> {
    let mut pull = own(number, ctx)?;
    if !matches!(pull.state, State::Draft | State::Open) {
        return Err(Error::conflict(format!(
            "#{number} is {}",
            pull.state.as_str()
        )));
    }
    let now = host::now_ms();
    if pull.fetching(now) {
        return Ok(pull);
    }
    fetch(&mut pull, now)?;
    pull.updated_ms = now;
    let author = Author::of(ctx.viewer.as_ref())?;
    save(&pull, "fetching", Some(&author), Value::Null)?;
    Ok(pull)
}

/// Lets CI run for the commit the caller looked at. The answer is a `git.approved` event.
pub fn approve(input: &Approve, ctx: &SlotContext) -> Result<Pull, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut pull = read(input.number)?;
    if input.expected_head != pull.head_sha {
        return Err(Error::conflict(format!(
            "{} has other commits now: look at it again",
            pull.head
        )));
    }
    if !pull.needs_approval() {
        return Err(Error::conflict(format!(
            "#{} needs no approval",
            pull.number
        )));
    }
    let job = format!("{}:{}", pull.number, host::ulid());
    git::approve(&ApproveRequest {
        job: job.clone(),
        source: pull.head_ref(),
        commit: pull.head_sha.clone(),
    })?;
    if let Some(source) = &mut pull.source {
        source.approval = Some(Approval {
            commit: pull.head_sha.clone(),
            by: author.clone(),
            job,
        });
    }
    pull.problem = None;
    pull.updated_ms = host::now_ms();
    let detail = json!({"sha": pull.head_sha});
    save(&pull, "approved", Some(&author), detail)?;
    Ok(pull)
}

fn check_proposals(author: &Author) -> Result<(), Error> {
    let open = sql::first(
        &format!(
            "SELECT COUNT(*) AS n FROM pulls WHERE {ACTIVE}
             AND json_extract(snapshot,'$.source') IS NOT NULL
             AND json_extract(snapshot,'$.author.account')=?"
        ),
        &params![&author.account],
    )?
    .and_then(|row| row.int("n"))
    .unwrap_or_default();
    if open >= PROPOSALS_EACH {
        return Err(Error::conflict(format!(
            "you have {open} open pull requests here: close one first"
        )));
    }
    Ok(())
}

pub fn open(mut input: Open, ctx: &SlotContext) -> Result<(Pull, bool), Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let source = input.take_source()?;
    if source.is_none() && !may(ctx, "open") {
        return Err(Error::denied(
            "a pull request for a branch here needs pulls.open",
        ));
    }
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
        let same_author = opened.author == author
            || (agent_notes(ctx)
                && opened.author.agent.is_none()
                && opened.author.account == author.account);
        if same_author && opened.title == input.title.trim() && opened.body == input.body.trim() {
            return Ok((opened, false));
        }
        return Err(Error::conflict(format!(
            "#{} is already open for these branches",
            opened.number
        )));
    }
    if source.is_some() && !may(ctx, "open") {
        check_proposals(&author)?;
    }
    let tips = Tips {
        base: tip(&base)?,
        head: match source {
            Some(_) => None,
            None => Some(tip(&input.head)?),
        },
    };
    let now = host::now_ms();
    let author = settings().opening_author(author, source.is_none(), agent_notes(ctx));
    let mut pull = input.pull(base, tips, author.clone(), now)?;
    pull.source = source;
    let row = sql::first(
        "INSERT INTO pulls (state,base,head,updated_ms,snapshot) VALUES (?,?,?,?,'')
         RETURNING number",
        &params![pull.state.as_str(), &pull.base, &pull.head, pull.updated_ms],
    )?;
    pull.number = row
        .and_then(|row| row.int("number"))
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| Error::internal("no number for the pull request"))?;
    let detail = if pull.source.is_some() {
        fetch(&mut pull, now)?;
        json!({"from": pull.head})
    } else {
        json!({"sha": pull.head_sha})
    };
    save(&pull, "opened", Some(&author), detail)?;
    Ok((pull, true))
}

pub fn edit(input: Edit, ctx: &SlotContext) -> Result<Pull, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut pull = own(input.number, ctx)?;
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
    let mut pull = own(number, ctx)?;
    pull.step(op)?;
    let now = host::now_ms();
    if op == "reopen" {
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
        if pull.source.is_some() {
            if !may(ctx, "open") {
                check_proposals(&author)?;
            }
            fetch(&mut pull, now)?;
        } else {
            pull.head_sha = tip(&pull.head)?;
        }
    }
    pull.updated_ms = now;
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
    let head = match pull.source {
        Some(_) => pull.head_sha.clone(),
        None => tip(&pull.head)?,
    };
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
        source: pull.head_ref(),
        expected_source: head,
        strategy: strategy.of_host(),
        message: (strategy == crate::model::Strategy::Squash).then(|| {
            input
                .message
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| pull.squash_message())
        }),
        delete_source: input.delete_branch.unwrap_or(settings.delete_branch)
            && pull.source.is_none()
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
        "git.fetched" => fetched(event, &data),
        "git.approved" => approved(event, &data),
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

/// The job a host's answer is for, and its pull request.
fn asked(data: &Value) -> Result<Option<(&str, Pull)>, Error> {
    let Some(job) = data["job"].as_str() else {
        return Ok(None);
    };
    let Some(number) = job.split(':').next().and_then(|n| n.parse().ok()) else {
        return Ok(None);
    };
    Ok(Some((job, read(number)?)))
}

/// What a host's answer says went wrong.
fn problem(data: &Value, asked: Asked) -> Problem {
    let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
    Problem {
        code: text("code"),
        message: text("message"),
        asked,
    }
}

/// The host's answer to [`fetch`]. It may be for a fetch asked for again since.
fn fetched(event: &Event, data: &Value) -> Result<(), Error> {
    let Some((job, mut pull)) = asked(data)? else {
        return Ok(());
    };
    let Some(source) = &mut pull.source else {
        return Ok(());
    };
    if source
        .fetching
        .as_ref()
        .is_none_or(|fetch| fetch.job != job)
    {
        return Ok(());
    }
    source.fetching = None;
    pull.updated_ms = event.time_ms;
    if data["ok"] != true {
        let problem = problem(data, Asked::Fetch);
        // There is nothing to look at if it never worked.
        if pull.head_sha.is_empty() && matches!(pull.state, State::Draft | State::Open) {
            pull.state = State::Closed;
        }
        pull.problem = Some(problem.clone());
        return save(&pull, "fetch_failed", None, json!(problem));
    }
    let sha = data["commit"].as_str().unwrap_or_default().to_owned();
    if !matches!(pull.state, State::Draft | State::Open) {
        // It closed or is landing: what it shows stays what it was.
        return save(&pull, "fetched", None, json!({"to": sha}));
    }
    let first = pull.head_sha.is_empty();
    let base = git::resolve(&heads(&pull.base))?;
    if first && let Some(base) = &base {
        if git::is_ancestor(&sha, base)? {
            let problem = Problem {
                code: "empty".into(),
                message: format!("{} already has everything on {}", pull.base, pull.head),
                asked: Asked::Fetch,
            };
            pull.state = State::Closed;
            pull.problem = Some(problem.clone());
            return save(&pull, "fetch_failed", None, json!(problem));
        }
        pull.base_sha.clone_from(base);
    }
    let from = std::mem::replace(&mut pull.head_sha, sha.clone());
    let detail = json!({"from": from, "to": sha});
    save(
        &pull,
        if from == sha { "fetched" } else { "pushed" },
        None,
        detail,
    )?;
    landed(&mut pull).map(|_| ())
}

/// The host's answer to [`approve`].
fn approved(event: &Event, data: &Value) -> Result<(), Error> {
    let Some((job, mut pull)) = asked(data)? else {
        return Ok(());
    };
    let Some(source) = &mut pull.source else {
        return Ok(());
    };
    if data["ok"] == true || source.approval.as_ref().is_none_or(|a| a.job != job) {
        return Ok(());
    }
    source.approval = None;
    let problem = problem(data, Asked::Approve);
    pull.problem = Some(problem.clone());
    pull.updated_ms = event.time_ms;
    save(&pull, "approve_failed", None, json!(problem))
}

/// The host's answer to [`merge`]. It may be for a merge asked for again since.
fn answered(event: &Event, data: &Value) -> Result<(), Error> {
    let Some((job, mut pull)) = asked(data)? else {
        return Ok(());
    };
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
        let problem = problem(data, Asked::Merge);
        pull.state = State::Open;
        pull.merged_by = None;
        pull.problem = Some(problem.clone());
        // A push that arrived while it was landing was left for now.
        if pull.source.is_none() {
            match git::resolve(&heads(&pull.head))? {
                Some(head) => pull.head_sha = head,
                None => pull.state = State::Closed,
            }
        }
        save(&pull, "merge_failed", None, json!(problem))
    }
}
