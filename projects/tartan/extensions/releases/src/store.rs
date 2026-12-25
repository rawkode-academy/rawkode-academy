//! SQL, Git and event handling for an installation. The actor serializes calls and deliveries.

use semver::Version;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tartan_ext::git::{self, CommitList, CommitQuery, TagRequest};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{EntityRef, Error, Event, SlotContext, effects, host, parse_json};

use crate::model::{
    Asset, Author, Place, Problem, Release, State, check_notes, parse_version, sort_key,
};
use crate::notes::{self, Change};
use crate::signatures::{self, Policy};

const OUT: &str = "state IN ('published','withdrawn')";
const PAGE: u32 = 30;
/// The most commits that notes are written from.
const COMMITS: u32 = 500;
/// A tag from longer ago than this was there before the installation: writing notes for each
/// such tag would read the whole history again and again.
const RECENT_MS: u64 = 24 * 60 * 60 * 1000;

pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|e| Error::invalid(e.to_string()))
}

pub fn place() -> Place {
    Place::new(host::config(), &host::installation())
}

fn release(row: &Row) -> Result<Release, Error> {
    serde_json::from_str(row.text("snapshot").unwrap_or_default())
        .map_err(|e| Error::internal(e.to_string()))
}

fn find(version: &Version) -> Result<Option<Release>, Error> {
    sql::first(
        "SELECT snapshot FROM releases WHERE version=?",
        &params![version.to_string()],
    )?
    .as_ref()
    .map(release)
    .transpose()
}

pub fn read(version: &str) -> Result<Release, Error> {
    find(&parse_version(version)?)?.ok_or_else(|| Error::not_found(format!("release {version}")))
}

/// One thing that happened.
#[derive(Serialize)]
pub struct Entry {
    pub at_ms: u64,
    pub author: Option<Author>,
    pub action: String,
    pub detail: Value,
}

pub fn history(version: &str) -> Result<Vec<Entry>, Error> {
    let rows = sql::query(
        "SELECT at_ms,author,action,detail FROM
         (SELECT * FROM entries WHERE version=? ORDER BY seq DESC LIMIT 100) ORDER BY seq",
        &params![version],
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

/// Stores `release` after `action` and tells subscribers: `release.published` when it comes
/// out, `release.updated` otherwise.
fn save(
    release: &Release,
    action: &str,
    author: Option<&Author>,
    detail: Value,
) -> Result<(), Error> {
    let version = parse_version(&release.version)?;
    sql::execute(
        "INSERT INTO releases (version,sort,prerelease,state,tag,snapshot) VALUES (?,?,?,?,?,?)
         ON CONFLICT (version) DO UPDATE SET state=excluded.state,tag=excluded.tag,
           snapshot=excluded.snapshot",
        &params![
            &release.version,
            sort_key(&version),
            i64::from(release.prerelease),
            release.state.as_str(),
            &release.tag,
            json!(release).to_string()
        ],
    )?;
    sql::execute(
        "INSERT INTO entries (version,at_ms,author,action,detail) VALUES (?,?,?,?,?)",
        &params![
            &release.version,
            release.updated_ms,
            author.map(|a| json!(a).to_string()).as_deref(),
            action,
            detail.to_string()
        ],
    )?;
    tell(release, action, author)
}

fn tell(release: &Release, action: &str, author: Option<&Author>) -> Result<(), Error> {
    let mut data = json!(release);
    data["action"] = json!(action);
    data["by"] = json!(author);
    effects::emit(
        if action == "published" {
            "release.published"
        } else {
            "release.updated"
        },
        Some(&EntityRef {
            kind: "release".into(),
            id: release.version.clone(),
        }),
        &data,
    )
}

/// The newest version below `version` that came out. A full release follows a full release, so
/// that its notes also cover what its pre-releases brought.
fn before(version: &Version) -> Result<Option<Release>, Error> {
    sql::first(
        &format!(
            "SELECT snapshot FROM releases WHERE {OUT} AND sort<? AND (?=0 OR prerelease=0)
             ORDER BY sort DESC LIMIT 1"
        ),
        &params![sort_key(version), i64::from(version.pre.is_empty())],
    )?
    .as_ref()
    .map(release)
    .transpose()
}

/// The release to use: the newest full one that is not withdrawn.
pub fn latest() -> Result<Option<Release>, Error> {
    sql::first(
        "SELECT snapshot FROM releases WHERE state='published' AND prerelease=0
         ORDER BY sort DESC LIMIT 1",
        &[],
    )?
    .as_ref()
    .map(release)
    .transpose()
}

/// The commits of this place that `until` has and `since` lacks.
pub fn commits(place: &Place, since: &str, until: &str, limit: u32) -> Result<CommitList, Error> {
    git::commits(&CommitQuery {
        since: Some(since.into()),
        until: until.into(),
        path: place.path().map(str::to_owned),
        limit,
    })
}

fn changes(list: &CommitList) -> Vec<Change<'_>> {
    list.commits
        .iter()
        .map(|commit| Change {
            id: &commit.id,
            message: &commit.message,
        })
        .collect()
}

/// The commits its branch has and `release` leaves out.
pub fn newer(release: &Release) -> Result<CommitList, Error> {
    let head = match &release.branch {
        Some(branch) => tip(branch)?,
        None => release.commit.clone(),
    };
    if head == release.commit {
        return Ok(CommitList {
            commits: vec![],
            truncated: false,
        });
    }
    commits(&place(), &release.commit, &head, COMMITS)
}

/// Whether there is no release, not even a draft.
pub fn is_empty() -> Result<bool, Error> {
    Ok(sql::first("SELECT 1 FROM releases LIMIT 1", &[])?.is_none())
}

/// The version whose changes a release's notes leave out, and the notes.
fn written(
    place: &Place,
    version: &Version,
    commit: &str,
) -> Result<(Option<String>, String), Error> {
    let Some(previous) = before(version)? else {
        return Ok((None, "The first release.".into()));
    };
    let list = commits(place, &previous.commit, commit, COMMITS)?;
    let notes = notes::write(&changes(&list), list.truncated);
    Ok((Some(previous.version), notes))
}

/// What has changed since the last full release.
pub struct Unreleased {
    pub since: Option<String>,
    pub head: String,
    pub next: Version,
    pub list: CommitList,
}

pub fn unreleased(place: &Place) -> Result<Unreleased, Error> {
    let head = tip(&place.branch)?;
    let last = sql::first(
        &format!(
            "SELECT snapshot FROM releases WHERE {OUT} AND prerelease=0 ORDER BY sort DESC LIMIT 1"
        ),
        &[],
    )?
    .as_ref()
    .map(release)
    .transpose()?;
    let Some(last) = last else {
        return Ok(Unreleased {
            since: None,
            head,
            next: Version::new(0, 1, 0),
            list: CommitList {
                commits: vec![],
                truncated: false,
            },
        });
    };
    let list = commits(place, &last.commit, &head, COMMITS)?;
    let next = notes::next(&parse_version(&last.version)?, &changes(&list));
    Ok(Unreleased {
        since: Some(last.version),
        head,
        next,
        list,
    })
}

fn tip(branch: &str) -> Result<String, Error> {
    git::resolve(&format!("refs/heads/{branch}"))?
        .ok_or_else(|| Error::not_found(format!("there is no branch {branch}")))
}

fn is_commit(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The commit `version`'s tag names, if it has one.
fn tagged_commit(tag: &str) -> Result<Option<String>, Error> {
    git::resolve(&format!("refs/tags/{tag}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftInput {
    #[serde(default)]
    version: String,
    /// A branch, or a full commit id.
    #[serde(default, rename = "ref")]
    git_ref: String,
    #[serde(default)]
    notes: String,
}

/// Starts a release. A version whose tag exists already, such as one from before this was
/// installed, is taken over as published.
pub fn draft(input: DraftInput, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let place = place();
    let notes = check_notes(&input.notes)?;
    let version = match input.version.trim() {
        "" => unreleased(&place)?.next,
        text => parse_version(text)?,
    };
    if let Some(existing) = find(&version)? {
        return Err(Error::conflict(format!(
            "{version} is already {}",
            existing.state.as_str()
        )));
    }
    let tag = place.tag(&version);
    let now = host::now_ms();
    if let Some(commit) = tagged_commit(&tag)? {
        if !Policy::current()?.permits_tag_import() {
            return Err(Error::conflict(
                "this tag already exists and policy requires signing a draft",
            ));
        }
        let mut release = came_out(&place, &version, tag, commit, now);
        release.published_ms = None;
        if !notes.is_empty() {
            release.notes = notes;
            release.notes_edited = true;
        }
        save(&release, "recorded", Some(&author), Value::Null)?;
        return Ok(release);
    }
    let (commit, branch) = match input.git_ref.trim() {
        "" => (tip(&place.branch)?, Some(place.branch.clone())),
        commit if is_commit(commit) => (commit.to_owned(), None),
        branch => (tip(branch)?, Some(branch.to_owned())),
    };
    let notes_edited = !notes.is_empty();
    let (previous, written) = written(&place, &version, &commit)?;
    let release = Release {
        version: version.to_string(),
        prerelease: !version.pre.is_empty(),
        state: State::Draft,
        tag,
        commit,
        branch,
        previous,
        notes: if notes_edited { notes } else { written },
        notes_edited,
        assets: vec![],
        approvals: None,
        created_ms: now,
        updated_ms: now,
        published_ms: None,
        author: Some(author.clone()),
        published_by: None,
        job: None,
        problem: None,
        withdrawn: None,
    };
    save(
        &release,
        "drafted",
        Some(&author),
        json!({"commit": release.commit}),
    )?;
    Ok(release)
}

/// A release that begins as a tag somebody pushed.
fn came_out(place: &Place, version: &Version, tag: String, commit: String, at: u64) -> Release {
    let recent = host::now_ms().saturating_sub(at) < RECENT_MS;
    // The tag is what counts: without readable commits the notes stay empty.
    let (previous, notes) = if recent {
        written(place, version, &commit).unwrap_or_default()
    } else {
        Default::default()
    };
    Release {
        version: version.to_string(),
        prerelease: !version.pre.is_empty(),
        state: State::Published,
        tag,
        commit,
        branch: None,
        previous,
        notes,
        notes_edited: false,
        assets: vec![],
        approvals: None,
        created_ms: at,
        updated_ms: at,
        published_ms: Some(at),
        author: None,
        published_by: None,
        job: None,
        problem: None,
        withdrawn: None,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditInput {
    version: String,
    notes: String,
}

pub fn edit(input: EditInput, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let notes = check_notes(&input.notes)?;
    let mut release = read(&input.version)?;
    if release.notes != notes {
        release.notes = notes;
        release.notes_edited = true;
        release.updated_ms = host::now_ms();
        save(&release, "edited", Some(&author), Value::Null)?;
    }
    Ok(release)
}

/// Writes the notes from the commits, over whatever they were.
pub fn write_notes(version: &str, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut release = read(version)?;
    let (previous, notes) = written(&place(), &parse_version(version)?, &release.commit)?;
    release.previous = previous;
    release.notes = notes;
    release.notes_edited = false;
    release.updated_ms = host::now_ms();
    save(&release, "notes_written", Some(&author), Value::Null)?;
    Ok(release)
}

/// Moves a draft to where its branch is now, and its notes with it unless a person wrote them.
pub fn update(version: &str, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut release = read(version)?;
    release.drafted("moved")?;
    let branch = release
        .branch
        .clone()
        .ok_or_else(|| Error::conflict(format!("{version} follows no branch")))?;
    let commit = tip(&branch)?;
    if commit == release.commit {
        return Ok(release);
    }
    release.commit = commit;
    release.approvals = None;
    if !release.notes_edited {
        let (previous, notes) = written(&place(), &parse_version(version)?, &release.commit)?;
        release.previous = previous;
        release.notes = notes;
    }
    release.problem = None;
    release.updated_ms = host::now_ms();
    save(
        &release,
        "moved",
        Some(&author),
        json!({"commit": release.commit}),
    )?;
    Ok(release)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishInput {
    version: String,
    expected_commit: Option<String>,
}

/// Store only a proof of the current draft, recording the accountable caller.
pub fn sign(version: &str, block: String, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut release = read(version)?;
    let did = signatures::sign(&mut release, block)?;
    release.updated_ms = host::now_ms();
    save(&release, "signed", Some(&author), json!({"did":did}))?;
    Ok(release)
}

/// Asks the host for the tag. The answer is a `git.tagged` event.
pub fn publish(input: PublishInput, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut release = read(&input.version)?;
    let now = host::now_ms();
    release.publishable(now)?;
    // Publish only what the caller saw.
    if input
        .expected_commit
        .is_some_and(|expected| expected != release.commit)
    {
        return Err(Error::conflict(format!(
            "{} is at another commit now: look at it again",
            release.version
        )));
    }
    signatures::authorize(&mut release)?;
    let title = place().title(&parse_version(&release.version)?);
    let job = host::ulid();
    git::create_tag(&TagRequest {
        job: job.clone(),
        name: format!("refs/tags/{}", release.tag),
        commit: release.commit.clone(),
        message: Some(
            format!("{title}\n\n{}", release.notes)
                .trim_end()
                .to_owned(),
        ),
    })?;
    release.state = State::Publishing;
    release.job = Some(job);
    release.problem = None;
    release.published_by = Some(author.clone());
    release.updated_ms = now;
    save(&release, "publishing", Some(&author), Value::Null)?;
    Ok(release)
}

pub fn discard(version: &str, ctx: &SlotContext) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let release = read(version)?;
    release.drafted("discarded")?;
    for table in ["entries", "releases"] {
        sql::execute(
            &format!("DELETE FROM {table} WHERE version=?"),
            &params![&release.version],
        )?;
    }
    tell(&release, "discarded", Some(&author))?;
    Ok(release)
}

/// Changes a release that a person named with `change`, and records it as `action`.
pub fn change(
    version: &str,
    action: &str,
    detail: Value,
    ctx: &SlotContext,
    change: impl FnOnce(&mut Release) -> Result<(), Error>,
) -> Result<Release, Error> {
    let author = Author::of(ctx.viewer.as_ref())?;
    let mut release = read(version)?;
    change(&mut release)?;
    release.updated_ms = host::now_ms();
    save(&release, action, Some(&author), detail)?;
    Ok(release)
}

pub fn attach(version: &str, asset: Asset, ctx: &SlotContext) -> Result<Release, Error> {
    let detail = json!({"name": asset.name.trim()});
    change(version, "attached", detail, ctx, |release| {
        release.attach(asset)
    })
}

/// A page of releases, newest version first.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub state: Option<String>,
    pub before: Option<String>,
}

pub fn list(filter: &Filter) -> Result<(Vec<Release>, Option<String>), Error> {
    let which = match filter.state.as_deref() {
        None | Some("all") => "1",
        Some("draft") => "state IN ('draft','publishing')",
        Some("published") => "state='published'",
        Some("withdrawn") => "state='withdrawn'",
        Some(other) => return Err(Error::invalid(format!("no state {other}"))),
    };
    let before = filter
        .before
        .as_deref()
        .map(parse_version)
        .transpose()?
        .map(|version| sort_key(&version));
    let mut rows = sql::query(
        &format!(
            "SELECT snapshot FROM releases WHERE {which} AND (? IS NULL OR sort<?)
             ORDER BY sort DESC LIMIT ?"
        ),
        &params![before.as_deref(), before.as_deref(), PAGE + 1],
    )?;
    let more = rows.len() > PAGE as usize;
    rows.truncate(PAGE as usize);
    let releases = rows.iter().map(release).collect::<Result<Vec<_>, _>>()?;
    let next = releases.last().filter(|_| more).map(|r| r.version.clone());
    Ok((releases, next))
}

pub fn on_event(event: &Event) -> Result<(), Error> {
    let data = parse_json(&event.data)?;
    match event.kind.as_str() {
        "ref.updated" => tag_moved(event, &data),
        "git.tagged" => answered(event, &data),
        _ => Ok(()),
    }
}

/// Follows a tag that somebody pushed, moved or deleted.
fn tag_moved(event: &Event, data: &Value) -> Result<(), Error> {
    let place = place();
    let Some((tag, version)) = data["ref_name"]
        .as_str()
        .and_then(|name| name.strip_prefix("refs/tags/"))
        .and_then(|tag| Some((tag, place.version(tag)?)))
    else {
        return Ok(());
    };
    let known = find(&version)?;
    // Where the tag is now, and not where it was then: a later event may say the same again.
    let Some(commit) = tagged_commit(tag)? else {
        return match known {
            Some(mut release) if release.is_out() && release.tag == tag => {
                release.state = State::Draft;
                release.withdrawn = None;
                release.published_ms = None;
                release.published_by = None;
                release.updated_ms = event.time_ms;
                save(&release, "tag_deleted", None, Value::Null)
            }
            _ => Ok(()),
        };
    };
    // Direct pushes cannot supply a fresh proof. Under a threshold policy,
    // only our own verified publication's git.tagged receipt can publish.
    // Keep the unsigned, unprotected workflow compatible with earlier releases.
    let protected = !Policy::current().is_ok_and(|p| p.permits_tag_import())
        || known.as_ref().is_some_and(|r| r.approvals.is_some());
    if protected {
        if let Some(mut release) = known
            && release.is_out()
            && release.commit != commit
        {
            release.state = State::Draft;
            release.approvals = None;
            release.published_by = None;
            release.published_ms = None;
            release.withdrawn = None;
            release.job = None;
            release.updated_ms = event.time_ms;
            release.problem = Some(Problem {
                code: "tag_moved".into(),
                message: "The protected tag moved. Review the release before signing again.".into(),
            });
            save(&release, "publish_failed", None, json!(release.problem))?;
        }
        return Ok(());
    }
    match known {
        None => {
            let release = came_out(&place, &version, tag.to_owned(), commit, event.time_ms);
            let detail = json!({"commit": release.commit});
            save(&release, "published", None, detail)
        }
        Some(release) if !release.is_out() => published(release, commit, event.time_ms),
        Some(mut release) if release.commit != commit => {
            let from = std::mem::replace(&mut release.commit, commit);
            release.updated_ms = event.time_ms;
            let detail = json!({"from": from, "to": release.commit});
            save(&release, "tag_moved", None, detail)
        }
        Some(_) => Ok(()),
    }
}

/// Marks a draft as published at `commit`. A tag pushed by hand has no publisher.
fn published(mut release: Release, commit: String, at: u64) -> Result<(), Error> {
    if release.state != State::Publishing {
        release.published_by = None;
    }
    release.state = State::Published;
    release.commit = commit;
    release.problem = None;
    release.published_ms = Some(at);
    release.updated_ms = at;
    let author = release.published_by.clone();
    let detail = json!({"commit": release.commit});
    save(&release, "published", author.as_ref(), detail)
}

/// The host's answer to [`publish`]. The tag's own event may have come first, and it may be
/// for a publication asked for again since.
fn answered(event: &Event, data: &Value) -> Result<(), Error> {
    let Some(job) = data["job"].as_str() else {
        return Ok(());
    };
    let Some(row) = sql::first(
        "SELECT snapshot FROM releases WHERE json_extract(snapshot,'$.job')=?",
        &params![job],
    )?
    else {
        return Ok(());
    };
    let mut release = release(&row)?;
    release.job = None;
    if release.is_out() {
        // Nothing to tell: only the finished job goes.
        sql::execute(
            "UPDATE releases SET snapshot=? WHERE version=?",
            &params![json!(release).to_string(), &release.version],
        )?;
        return Ok(());
    }
    if data["ok"] == true
        && signatures::still_authorized(&release)
        && tagged_commit(&release.tag)?.as_ref() == Some(&release.commit)
    {
        let commit = release.commit.clone();
        return published(release, commit, event.time_ms);
    }
    let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
    let problem = if data["ok"] == true {
        Problem {
            code: "publication_changed".into(),
            message: "The tag or signer policy changed while publishing. Review the draft.".into(),
        }
    } else {
        Problem {
            code: text("code"),
            message: text("message"),
        }
    };
    release.state = State::Draft;
    release.published_by = None;
    release.problem = Some(problem.clone());
    release.updated_ms = event.time_ms;
    save(&release, "publish_failed", None, json!(problem))
}
