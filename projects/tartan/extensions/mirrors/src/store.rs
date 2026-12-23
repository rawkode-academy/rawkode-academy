//! When mirrors are pushed, and what came of it. The actor serializes calls and deliveries.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use tartan_ext::git::{self, Lease, PushRequest};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, effects, host, parse_json};

use crate::model::{self, Answer, Mirror, Push, Record};

/// Every mirror is pushed again this long after the last push, to catch up with whatever an
/// event did not tell.
const SWEEP_MS: u64 = 10 * 60 * 1000;
/// Settings come from the main branch and apply a moment after it moves.
const SETTLE_MS: u64 = 30 * 1000;
const SWEEP: &str = "sweep";
const SETTLE: &str = "settle";
const CONFIG_BRANCH: &str = "refs/heads/main";

/// A mirror, what is wrong with its settings if anything, and what is known of it.
pub struct Listed {
    pub name: String,
    pub settings: Result<Mirror, String>,
    pub record: Record,
}

fn read<T: DeserializeOwned>(row: &Row, column: &str) -> Result<T, Error> {
    serde_json::from_str(row.text(column).unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))
}

/// What is known of mirror `name` at `url`. A mirror that moved elsewhere starts afresh.
fn find(name: &str, url: &str) -> Result<(Record, BTreeMap<String, String>), Error> {
    let row = sql::first(
        "SELECT record,confirmed FROM mirrors WHERE name=?",
        &params![name],
    )?;
    if let Some(row) = row {
        let record: Record = read(&row, "record")?;
        if record.url == url {
            return Ok((record, read(&row, "confirmed")?));
        }
    }
    Ok((Record::new(url), BTreeMap::new()))
}

fn save(
    name: &str,
    job: Option<&str>,
    record: &Record,
    confirmed: &BTreeMap<String, String>,
) -> Result<(), Error> {
    sql::execute(
        "INSERT INTO mirrors (name,job,record,confirmed) VALUES (?,?,?,?)
         ON CONFLICT (name) DO UPDATE SET job=excluded.job,record=excluded.record,
           confirmed=excluded.confirmed",
        &params![
            name,
            job,
            json!(record).to_string(),
            json!(confirmed).to_string()
        ],
    )?;
    effects::emit(
        "mirror.updated",
        Some(&EntityRef {
            kind: "mirror".into(),
            id: name.to_owned(),
        }),
        &json!({"name": name, "state": record.state, "pushing": record.pushing_since.is_some()}),
    )
}

pub fn list() -> Result<Vec<Listed>, Error> {
    model::configured(&host::config())
        .into_iter()
        .map(|(name, settings)| {
            let url = settings.as_ref().map_or("", |mirror| mirror.url.as_str());
            let (record, _) = find(&name, url)?;
            Ok(Listed {
                name,
                settings,
                record,
            })
        })
        .collect()
}

/// The settings of the mirror `name`.
pub fn mirror(name: &str) -> Result<Mirror, Error> {
    model::configured(&host::config())
        .into_iter()
        .find(|(configured, _)| configured == name)
        .ok_or_else(|| Error::not_found(format!("mirror {name}")))?
        .1
        .map_err(Error::invalid)
}

/// Asks for a push to a mirror, or for one more once the running one ends.
pub fn push(name: &str, mirror: &Mirror) -> Result<(), Error> {
    let now = host::now_ms();
    let (mut record, confirmed) = find(name, &mirror.url)?;
    if record.pushing(now) {
        if !record.again {
            record.again = true;
            sql::execute(
                "UPDATE mirrors SET record=? WHERE name=?",
                &params![json!(record).to_string(), name],
            )?;
        }
        return Ok(());
    }
    let job = host::ulid();
    let leases = match mirror.push {
        Push::ForceWithLease => confirmed
            .iter()
            .map(|(ref_name, commit)| Lease {
                ref_name: ref_name.clone(),
                commit: commit.clone(),
            })
            .collect(),
        Push::FastForward | Push::Force => Vec::new(),
    };
    let asked = git::push(&PushRequest {
        job: job.clone(),
        deploy_key: name.to_owned(),
        url: mirror.url.clone(),
        host_key: mirror.host_key.clone(),
        mode: mirror.push.mode(),
        branches: mirror.branches(),
        leases,
    });
    record.again = false;
    match asked {
        Ok(()) => {
            record.pushing_since = Some(now);
            save(name, Some(&job), &record, &confirmed)
        }
        // One mirror that cannot be pushed to does not hold up the others.
        Err(error) => {
            record.failed(format!("Not pushed: {error:?}"), now);
            save(name, None, &record, &confirmed)
        }
    }
}

/// Pushes every mirror whose settings are valid, and again in a while.
pub fn push_all() -> Result<(), Error> {
    effects::set_timer(SWEEP, host::now_ms() + SWEEP_MS);
    push_those(|_| true)
}

fn push_those(wanted: impl Fn(&Mirror) -> bool) -> Result<(), Error> {
    for (name, mirror) in model::configured(&host::config()) {
        if let Ok(mirror) = mirror
            && wanted(&mirror)
        {
            push(&name, &mirror)?;
        }
    }
    Ok(())
}

pub fn on_event(event: &Event) -> Result<(), Error> {
    let data = parse_json(&event.data)?;
    match event.kind.as_str() {
        "ref.updated" => {
            let moved = data["ref_name"].as_str().unwrap_or_default();
            if moved == CONFIG_BRANCH {
                effects::set_timer(SETTLE, host::now_ms() + SETTLE_MS);
            }
            push_those(|mirror| mirror.follows(moved))
        }
        "git.pushed" => answered(data),
        _ => Ok(()),
    }
}

/// Takes in the host's answer to a push. One for a push given up on, or for a mirror that is
/// configured differently by now, changes nothing.
fn answered(data: Value) -> Result<(), Error> {
    let Some(row) = sql::first(
        "SELECT name,record,confirmed FROM mirrors WHERE job=?",
        &params![data["job"].as_str().unwrap_or_default()],
    )?
    else {
        return Ok(());
    };
    let name = row.text("name").unwrap_or_default().to_owned();
    let mut record: Record = read(&row, "record")?;
    let mut confirmed: BTreeMap<String, String> = read(&row, "confirmed")?;
    let answer: Answer =
        serde_json::from_value(data).map_err(|e| Error::internal(e.to_string()))?;
    model::confirm(&mut confirmed, &answer);
    record.answered(&answer, host::now_ms());
    save(&name, None, &record, &confirmed)?;
    match mirror(&name) {
        Ok(mirror) if record.again || mirror.url != record.url => push(&name, &mirror),
        _ => Ok(()),
    }
}
