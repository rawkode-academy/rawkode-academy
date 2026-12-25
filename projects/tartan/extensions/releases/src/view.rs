//! Views use the same operations as agents' tools.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, account, context, may, route_param};

use crate::model::{Asset, Author, Release, State};
use crate::store::{self, Entry};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

fn tone(state: State) -> Tone {
    match state {
        State::Draft => Tone::Muted,
        State::Publishing => Tone::Warning,
        State::Published => Tone::Success,
        State::Withdrawn => Tone::Danger,
    }
}

fn label(state: State) -> &'static str {
    match state {
        State::Draft => "Draft",
        State::Publishing => "Publishing",
        State::Published => "Published",
        State::Withdrawn => "Withdrawn",
    }
}

fn person(author: &Author) -> Value {
    let who = if account::is_person(&author.account) {
        ui::person(&author.account)
    } else {
        ui::text(&author.account)
    };
    if author.agent.is_some() {
        ui::row(vec![ui::badge("Agent", Tone::Info), who])
    } else {
        who
    }
}

/// The UTC day of a time, as `2026-12-22`.
fn day(ms: u64) -> String {
    // Howard Hinnant's `civil_from_days`, for days from 1970 on.
    let days = ms / DAY_MS + 719_468;
    let era = days / 146_097;
    let of_era = days % 146_097;
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn short(sha: &str) -> String {
    sha.chars().take(10).collect()
}

fn count(number: usize, truncated: bool) -> String {
    match number {
        1 => "1 commit".into(),
        n if truncated => format!("more than {n} commits"),
        n => format!("{n} commits"),
    }
}

/// What a list row shows. `latest` is the version to use.
pub fn listed(release: &Release, latest: Option<&str>) -> Value {
    let label = match release.state {
        State::Published if latest == Some(release.version.as_str()) => "Latest",
        State::Published if release.prerelease => "Pre-release",
        state => label(state),
    };
    json!({
        "version": release.version,
        "state": release.state,
        "prerelease": release.prerelease,
        "label": label,
        "tag": release.tag,
        "commit": release.commit,
        "author": release.published_by.as_ref().or(release.author.as_ref()).map(|a| &a.account),
        "date": release.published_ms.unwrap_or(release.updated_ms),
    })
}

fn rows() -> Value {
    ui::query_list(
        "list",
        json!({}),
        "releases",
        &[
            ui::QueryColumn {
                key: "label",
                title: "State",
                kind: Some("badge"),
                tones: &[
                    ("Latest", Tone::Success),
                    ("Published", Tone::Muted),
                    ("Pre-release", Tone::Info),
                    ("Draft", Tone::Warning),
                    ("Publishing", Tone::Warning),
                    ("Withdrawn", Tone::Danger),
                ],
                ..Default::default()
            },
            ui::QueryColumn {
                key: "version",
                title: "Version",
                place: Some("title"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "tag",
                title: "Tag",
                place: Some("meta"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "author",
                title: "By",
                kind: Some("person"),
                ..Default::default()
            },
            ui::QueryColumn {
                key: "date",
                title: "Date",
                kind: Some("date"),
                ..Default::default()
            },
        ],
        Some("{version}"),
        Some(("before", "before")),
    )
}

fn index(ctx: &SlotContext) -> Result<Value, Error> {
    let write = may(ctx, "publish");
    let new = || {
        ui::in_dialog(
            ui::link_button("New release", "new", Some("plus"), true),
            Some("c"),
        )
    };
    if store::is_empty()? {
        let tag = store::place().example();
        let mut nodes = vec![ui::empty(
            "No releases yet",
            Some(&format!(
                "A release is a version with its notes and a Git tag, such as {tag}. Pushing such a tag makes one too."
            )),
        )];
        if write {
            nodes.push(ui::row(vec![new()]));
        }
        return Ok(ui::stack(nodes));
    }
    let mut nodes = vec![];
    if write {
        let mut head = vec![new()];
        // Reading commits is for those who can release them. A missing branch is no reason to
        // hide the releases.
        if let Ok(unreleased) = store::unreleased(&store::place())
            && let Some(since) = &unreleased.since
        {
            head.push(ui::text_toned(
                match unreleased.list.commits.len() {
                    0 => format!("Nothing new since {since}"),
                    n => format!(
                        "{} since {since}. The next version is {}.",
                        capital(&count(n, unreleased.list.truncated)),
                        unreleased.next
                    ),
                },
                Tone::Muted,
            ));
        }
        nodes.push(ui::row(head));
    }
    nodes.push(rows());
    Ok(ui::stack(nodes))
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn new(in_dialog: bool) -> Value {
    let place = store::place();
    let next = store::unreleased(&place).map(|unreleased| unreleased.next.to_string());
    let version = match &next {
        Ok(next) => format!("Version (empty for {next})"),
        Err(_) => "Version, such as 1.2.0".into(),
    };
    let form = ui::form(
        vec![
            ui::input("version", Some(&version), next.is_err()),
            ui::input(
                "ref",
                Some(&format!(
                    "Branch or full commit id (empty for {})",
                    place.branch
                )),
                false,
            ),
            ui::textarea(
                "notes",
                Some("Notes, in Markdown (empty to write them from the commits)"),
                false,
            ),
        ],
        "Create draft",
        ui::action("draft", None, None),
    );
    page("New release", None, form, in_dialog)
}

/// A page with one form, which a dialog shows without the way back and the heading.
fn page(title: &str, back: Option<&str>, form: Value, in_dialog: bool) -> Value {
    if in_dialog {
        return form;
    }
    ui::stack(vec![
        ui::link(back.unwrap_or("Releases"), back.unwrap_or(".")),
        ui::heading(title, 2),
        form,
    ])
}

fn attach(version: &str, in_dialog: bool) -> Value {
    let form = ui::form(
        vec![
            ui::select(
                "kind",
                Some("Artifact"),
                &[("file", "File"), ("image", "OCI image")],
                Some("file"),
            ),
            ui::input("name", Some("Name"), true),
            ui::input("url", Some("Address (https://…)"), true),
            ui::input(
                "digest",
                Some("SHA-256 digest (required for images and signing)"),
                false,
            ),
        ],
        "Add artifact",
        ui::action("attach", Some(json!({"version": version})), None),
    );
    page(
        &format!("Add an artifact to {version}"),
        Some(version),
        form,
        in_dialog,
    )
}

fn withdraw(version: &str, in_dialog: bool) -> Value {
    let form = ui::form(
        vec![ui::textarea(
            "reason",
            Some("Why should nobody use it? Its tag stays."),
            true,
        )],
        "Withdraw",
        ui::action("withdraw", Some(json!({"version": version})), None),
    );
    page(
        &format!("Withdraw {version}"),
        Some(version),
        form,
        in_dialog,
    )
}

fn moment(entry: Entry) -> ui::Moment {
    let text = |key: &str| entry.detail[key].as_str().unwrap_or_default().to_owned();
    let (line, tone) = match entry.action.as_str() {
        "drafted" => (
            format!("drafted this at {}", short(&text("commit"))),
            Some(Tone::Muted),
        ),
        "recorded" => ("recorded this from its tag".into(), Some(Tone::Success)),
        "edited" => ("edited the notes".into(), None),
        "notes_written" => ("wrote the notes from the commits".into(), None),
        "moved" => (format!("moved this to {}", short(&text("commit"))), None),
        "publishing" => ("asked to publish this".into(), None),
        "publish_failed" => (
            format!("Not published: {}", text("message")),
            Some(Tone::Danger),
        ),
        "published" if entry.author.is_none() => (
            format!("Published by a pushed tag at {}", short(&text("commit"))),
            Some(Tone::Success),
        ),
        "published" => ("published this".into(), Some(Tone::Success)),
        "tag_deleted" => (
            "A draft again, because its tag was deleted".into(),
            Some(Tone::Warning),
        ),
        "tag_moved" => (
            format!(
                "Its tag was moved from {} to {}",
                short(&text("from")),
                short(&text("to"))
            ),
            Some(Tone::Warning),
        ),
        "signed" => (
            format!("signed the release as {}", text("did")),
            Some(Tone::Success),
        ),
        "signatures_cleared" => ("cleared draft signatures".into(), None),
        "attached" => (format!("added {}", text("name")), None),
        "detached" => (format!("removed {}", text("name")), None),
        "withdrawn" => (
            format!("withdrew this: {}", text("reason")),
            Some(Tone::Danger),
        ),
        "restored" => ("restored this".into(), Some(Tone::Success)),
        other => (other.into(), None),
    };
    let agent = entry.author.as_ref().is_some_and(|a| a.agent.is_some());
    ui::Moment {
        time: entry.at_ms,
        actor: entry
            .author
            .map(|a| a.account)
            .filter(|id| account::is_person(id)),
        text: if agent {
            format!("via agent · {line}")
        } else {
            line
        },
        tone,
        ..Default::default()
    }
}

/// The controls someone who may write has.
fn controls(release: &Release) -> Vec<Value> {
    let version = &release.version;
    let step = |op: &str, confirm: Option<&str>| {
        ui::action(op, Some(json!({"version": version})), confirm)
    };
    let write_notes = || {
        let confirm = release
            .notes_edited
            .then_some("Replace the notes with ones written from the commits?");
        ui::button(
            "Write notes from commits",
            step("write_notes", confirm),
            Some(Tone::Muted),
        )
    };
    let add = || {
        ui::in_dialog(
            ui::link_button(
                "Add artifact",
                format!("{version}/attach"),
                Some("plus"),
                false,
            ),
            None,
        )
    };
    match release.state {
        State::Draft => vec![
            ui::button(
                "Publish",
                ui::action(
                    "publish",
                    Some(json!({"version": version, "expected_commit": release.commit})),
                    Some(&format!(
                        "Publish {version}? This creates the tag {} at {}.",
                        release.tag,
                        short(&release.commit)
                    )),
                ),
                Some(Tone::Success),
            ),
            write_notes(),
            add(),
            ui::button(
                "Discard",
                step("discard", Some("Discard this draft and its notes?")),
                Some(Tone::Danger),
            ),
        ],
        State::Publishing => vec![],
        State::Published => vec![
            write_notes(),
            if release.editable_assets() {
                add()
            } else {
                ui::badge("Signed artifacts", Tone::Success)
            },
            ui::in_dialog(
                ui::link_button("Withdraw", format!("{version}/withdraw"), None, false),
                None,
            ),
        ],
        State::Withdrawn => vec![ui::button("Restore", step("restore", None), None)],
    }
}

fn files(release: &Release, write: bool) -> Value {
    let row = |asset: &Asset| {
        let mut cells = vec![
            match asset.kind {
                tartan_release_statement::Kind::File => ui::link(&asset.name, &asset.url),
                tartan_release_statement::Kind::Image => {
                    ui::link(format!("Image · {}", asset.name), &asset.url)
                }
            },
            asset
                .digest
                .as_ref()
                .map_or_else(|| ui::text("none"), ui::mono),
        ];
        if write {
            let payload = json!({"version": release.version, "name": asset.name});
            let confirm = format!("Remove {}?", asset.name);
            cells.push(ui::button(
                "Remove",
                ui::action("detach", Some(payload), Some(&confirm)),
                Some(Tone::Muted),
            ));
        }
        cells
    };
    let columns: &[&str] = if write {
        &["Artifact", "Digest", ""]
    } else {
        &["Artifact", "Digest"]
    };
    ui::section(
        "Artifacts",
        vec![ui::table(columns, release.assets.iter().map(row).collect())],
    )
}

fn commit(ctx: &SlotContext, sha: &str) -> Value {
    match context::base_path(ctx, false) {
        Some(base) => ui::link(short(sha), format!("{base}/change/{sha}")),
        None => ui::mono(short(sha)),
    }
}

/// What a reader must know before the notes.
fn alerts(release: &Release, write: bool) -> Vec<Value> {
    let mut nodes = vec![];
    if let Some(reason) = &release.withdrawn {
        nodes.push(ui::alert(
            Tone::Danger,
            "Do not use this release",
            Some(ui::text(reason)),
        ));
    }
    if let Some(problem) = &release.problem {
        nodes.push(ui::alert(
            Tone::Danger,
            "It was not published",
            Some(ui::text(&problem.message)),
        ));
    }
    if release.state == State::Publishing {
        nodes.push(ui::alert(
            Tone::Info,
            "Publishing",
            Some(ui::text(format!(
                "The forge is creating the tag {}.",
                release.tag
            ))),
        ));
    }
    if write
        && release.state == State::Draft
        && let Some(branch) = &release.branch
        && let Ok(list) = store::newer(release)
        && !list.commits.is_empty()
    {
        nodes.push(ui::alert(
            Tone::Warning,
            &format!(
                "{branch} has {} that this draft leaves out",
                count(list.commits.len(), list.truncated)
            ),
            Some(ui::button(
                &format!("Move to the tip of {branch}"),
                ui::action("update", Some(json!({"version": release.version})), None),
                None,
            )),
        ));
    }
    nodes
}

fn state_badges(release: &Release, latest: bool) -> Vec<Value> {
    let mut nodes = vec![if latest {
        ui::badge("Latest", Tone::Success)
    } else {
        ui::badge(label(release.state), tone(release.state))
    }];
    if release.prerelease {
        nodes.push(ui::badge("Pre-release", Tone::Info));
    }
    nodes
}

fn detail(ctx: &SlotContext, version: &str) -> Result<Value, Error> {
    let release = store::read(version)?;
    let latest = store::latest()?.is_some_and(|l| l.version == release.version);
    let write = may(ctx, "publish");
    let mut badges = state_badges(&release, latest);
    badges.push(ui::mono(&release.tag));
    let mut main = alerts(&release, write);
    if let Some(approvals) = &release.approvals {
        for approval in &approvals.entries {
            let name = approval
                .handle
                .as_ref()
                .map_or_else(|| approval.did.clone(), |handle| format!("@{handle}"));
            main.push(ui::row(vec![
                ui::badge(format!("Signed by {name}"), Tone::Success),
                ui::mono(&approval.did),
            ]));
        }
    }
    if release.state == State::Draft {
        let policy = crate::signatures::Policy::current()?;
        if policy.required > 0 {
            let count = release.approvals.as_ref().map_or(0, |s| s.entries.len());
            main.push(ui::text(format!(
                "{count} of {} signatures collected. Use tt release sign to sign this draft.",
                policy.required
            )));
        }
    }
    if write {
        main.push(ui::markdown_editor(
            "notes",
            &release.notes,
            Some("Notes"),
            Some(ui::action(
                "edit",
                Some(json!({"version": release.version})),
                None,
            )),
        ));
        let controls = controls(&release);
        if !controls.is_empty() {
            main.push(ui::row(controls));
        }
    } else if !release.notes.is_empty() {
        main.push(ui::markdown(&release.notes));
    }
    if !release.assets.is_empty() {
        main.push(files(&release, write && release.editable_assets()));
    }
    main.push(ui::timeline(
        store::history(&release.version)?
            .into_iter()
            .map(moment)
            .collect(),
    ));
    let mut facts = vec![("Commit".to_owned(), commit(ctx, &release.commit))];
    if let Some(at) = release.published_ms {
        facts.push(("Published".into(), ui::text(day(at))));
    }
    if let Some(by) = &release.published_by {
        facts.push(("Published by".into(), person(by)));
    }
    if let Some(by) = &release.author {
        facts.push(("Drafted by".into(), person(by)));
    }
    if let Some(previous) = &release.previous {
        facts.push(("Changes since".into(), ui::link(previous, previous)));
    }
    Ok(ui::stack(vec![
        ui::heading(&release.version, 2),
        ui::row(badges),
        ui::split(main, vec![ui::kv(facts)]),
    ]))
}

/// The overview's card: the release to use.
fn widget() -> Result<Value, Error> {
    let Some(release) = store::latest()? else {
        return Ok(ui::empty("No releases yet", None));
    };
    let mut lines = vec![ui::link(&release.version, &release.version)];
    if let Some(at) = release.published_ms {
        let text = format!("Published {}", day(at));
        lines.push(ui::text_toned(text, Tone::Muted));
    }
    Ok(ui::stack(lines))
}

pub fn render(renderer: &str, ctx: &SlotContext, props: &Value) -> Result<String, Error> {
    let in_dialog = props["dialog"] == true;
    let version = || route_param(ctx, "version").ok_or_else(|| Error::not_found("release"));
    let content = match renderer {
        "releases" => index(ctx)?,
        "release" => detail(ctx, version()?)?,
        "latest" => widget()?,
        // A form stays as it is while somebody fills it in.
        _ => {
            let form = match renderer {
                "new" => new(in_dialog),
                "attach" => attach(&store::read(version()?)?.version, in_dialog),
                "withdraw" => withdraw(&store::read(version()?)?.version, in_dialog),
                _ => return Err(Error::not_found("renderer")),
            };
            return Ok(ui::doc(form).to_string());
        }
    };
    Ok(ui::doc_refreshing(
        content,
        &[
            "x.releases.tartan.rawkode.academy.release.published",
            "x.releases.tartan.rawkode.academy.release.updated",
        ],
    )
    .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_calendar_days() {
        for (days, text) in [
            (0, "1970-01-01"),
            (59, "1970-03-01"),
            (11_016, "2000-02-29"),
            (19_782, "2024-02-29"),
            (20_809, "2026-12-22"),
        ] {
            assert_eq!(day(days * DAY_MS + DAY_MS - 1), text);
        }
    }

    #[test]
    fn counts_read_as_words() {
        assert_eq!(count(1, false), "1 commit");
        assert_eq!(count(500, true), "more than 500 commits");
        assert_eq!(capital(&count(500, true)), "More than 500 commits");
    }
}
