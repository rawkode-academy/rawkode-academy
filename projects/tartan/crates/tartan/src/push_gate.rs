//! Checks a push before it reaches the Git host. The gateway reads the ref commands at the start
//! of a `git-receive-pack` request and either forwards the whole request or answers it itself,
//! in Git's own format, so `git push` shows the reason beside each ref.
//!
//! The forge's own rules come first: only its owners push to `main`, and what else somebody may
//! push depends on their permissions in the repository's `access`. Then the installations that
//! gate `ref.update` are asked.
//!
//! An extension may have to see which files a push changes, and the commits are still in the
//! request then. The gateway stores them on the Git host under [`INCOMING`], asks again, and
//! forwards the push without them. Nothing else sees that ref, and it goes right after.
//!
//! An owner's push with the sign-in of `tt` does not administer the forge until they allow it
//! ([`crate::git_sign_in`]). When that is all that stands in the way, the refusal says so.
//!
//! A push that an extension could not check is refused, except for people who administer the
//! forge: the configuration that installs a broken extension lives on `main`, so somebody has to
//! be able to push the fix. An agent isn't let past, whoever it acts for.

use anyhow::Context as _;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt, stream};
use std::collections::BTreeSet;

use tartan_config::access::{BRANCHES_PUSH, BUILDS_TRUSTED, Permissions, TAGS_PUSH};
use tartan_forge::{
    GateRefs, GateReply, GatedRepo, INCOMING, MirroredBranches, NodeInfo, RefChange, RefVia,
    RepoStatusQuery, ask_ref_gates, is_mirrored, ref_gates, repo_handle,
};
use tartan_identity_api::SessionKind;

use crate::ApiError;
use crate::access::{Principal, PrincipalKind};
use crate::auth::random_secret;
use crate::gateway::GatewayState;
use crate::git_proxy;

/// The most bytes of ref commands read before asking.
const COMMANDS_MAX: usize = 4 * 1024 * 1024;
/// The branch that only the forge's owners push to, whose configuration applies.
const MAIN: &str = "refs/heads/main";
/// What an owner does to push to a protected `main` with the sign-in of `tt`.
const ALLOW_MAIN: &str = "run `tt allow-main`, then push again";
const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

/// The ref commands of a push, and what its client understands.
#[derive(Debug, Default, PartialEq, Eq)]
struct Commands {
    changes: Vec<RefChange>,
    report: bool,
    side_band: bool,
    push_options: bool,
    /// The commits where a shallow clone's history ends.
    shallow: Vec<String>,
}

/// Why somebody who is not an owner may not make `changes`, if so: a push lands whole or not at
/// all. `mirrored` is the branches that are copied to other Git hosts, which may run what
/// arrives there with their own secrets.
fn against_permissions(
    permissions: &Permissions,
    changes: &[RefChange],
    mirrored: &BTreeSet<String>,
) -> Option<String> {
    changes.iter().find_map(|change| {
        let name = change.ref_name.as_str();
        if name == MAIN {
            return Some(
                "only the forge's owners push to main; push a branch and open a pull request"
                    .to_owned(),
            );
        }
        let needed = if let Some(branch) = name.strip_prefix("refs/heads/") {
            if is_mirrored(branch, mirrored) && !permissions.allow(BUILDS_TRUSTED) {
                return Some(format!(
                    "{branch} is copied to another Git host, so pushing it needs the \
                     {BUILDS_TRUSTED} permission"
                ));
            }
            BRANCHES_PUSH
        } else if name.starts_with("refs/tags/") {
            TAGS_PUSH
        } else {
            return Some("only branches and tags can be pushed here".to_owned());
        };
        (!permissions.allow(needed))
            .then(|| format!("pushing {name} needs the {needed} permission"))
    })
}

/// Reserve the namespace and its ancestors (which would block ref creation).
/// This also applies to owners, even without installed extension gates.
fn reserved(name: &str) -> bool {
    matches!(name, "refs/notes" | "refs/notes/tartan") || name.starts_with("refs/notes/tartan/")
}

/// Why the forge itself refuses `changes`, if it does.
async fn against_rules(
    state: &GatewayState,
    repo: &NodeInfo,
    pusher: &Principal,
    changes: &[RefChange],
) -> anyhow::Result<Option<String>> {
    if changes.iter().any(|change| reserved(&change.ref_name)) {
        return Ok(Some("only the forge writes Tartan notes".to_owned()));
    }
    let handle = || repo_handle(&state.client, &repo.id, repo.pool.clone());
    if !pusher.owner {
        let mirrored = if pusher.permissions.allow(BUILDS_TRUSTED) {
            BTreeSet::new()
        } else {
            handle()?.send(MirroredBranches {}).await?
        };
        return Ok(against_permissions(&pusher.permissions, changes, &mirrored));
    }
    // An agent never changes who has access, and nor does a push that its owner did not allow.
    // Whether this push would is known only once its commits have arrived, so it goes through a
    // pull request, where that is checked.
    let agent = matches!(pusher.kind, PrincipalKind::Token { .. }) || !pusher.rights.admin;
    let refused = agent
        && changes.iter().any(|change| change.ref_name == MAIN)
        && !handle()?.send(RepoStatusQuery {}).await?.access.is_empty();
    if refused && pusher.may_allow_main() {
        return Ok(Some(format!(
            "main says who has access to this repository, so an owner allows a push to it first: \
             {ALLOW_MAIN}"
        )));
    }
    Ok(refused.then(|| {
        "main says who has access to this repository, so a token does not push to it; push a \
         branch and open a pull request"
            .to_owned()
    }))
}

/// Whether an extension that fails doesn't hold up `pusher`: a person who administers the forge.
fn gets_past_failures(pusher: &Principal) -> bool {
    let person = match pusher.kind {
        PrincipalKind::Session { kind, .. } => kind != SessionKind::Mcp,
        PrincipalKind::Token { .. } | PrincipalKind::Guest => false,
    };
    person && pusher.rights.admin
}

/// A push that may go on.
pub(crate) struct Cleared {
    /// What to forward.
    pub(crate) body: Body,
    /// Refs to delete once the Git host has answered.
    pub(crate) stored: Option<Stored>,
}

impl From<Body> for Cleared {
    fn from(body: Body) -> Self {
        Self { body, stored: None }
    }
}

/// The body to forward, or the answer to a push that may not land.
pub(crate) async fn ask(
    state: &GatewayState,
    repo: &NodeInfo,
    pusher: &Principal,
    headers: &HeaderMap,
    body: Body,
) -> Result<Cleared, Box<Response>> {
    let failed = |error: anyhow::Error| Box::new(ApiError::Unavailable(error).into_response());
    let gets_past_failures = gets_past_failures(pusher);
    let gates = match ref_gates(&state.client, &repo.id).await {
        Ok(gates) => gates,
        Err(error) if gets_past_failures => {
            tracing::warn!(repo = %repo.id, error = %format!("{error:#}"), "an administrator's push was not checked by extensions");
            Default::default()
        }
        Err(error) => return Err(failed(error)),
    };
    let unreadable = |message: &'static str| {
        Box::new((StatusCode::BAD_REQUEST, format!("{message}\n")).into_response())
    };
    if headers.contains_key(header::CONTENT_ENCODING) {
        return Err(unreadable("this repository takes no compressed pushes"));
    }
    let mut rest = body.into_data_stream();
    let mut read = Vec::new();
    let (commands, length) = loop {
        match parse(&read) {
            Ok(Some(found)) => break found,
            Ok(None) if read.len() <= COMMANDS_MAX => {}
            Ok(None) => return Err(unreadable("this push names too many refs")),
            Err(message) => return Err(unreadable(message)),
        }
        match rest.next().await {
            Some(Ok(chunk)) => read.extend_from_slice(&chunk),
            Some(Err(_)) | None => return Err(unreadable("the push ended early")),
        }
    };
    // A small push arrives in one piece, with its pack right behind the commands.
    let behind = Bytes::from(read.split_off(length));
    let mut rest = stream::iter([Ok(behind)]).chain(rest);
    // Git first sends an empty request to see whether its credentials are taken.
    if !commands.changes.is_empty() {
        let refused = match against_rules(state, repo, pusher, &commands.changes).await {
            Ok(refused) => refused,
            Err(error) => return Err(failed(error)),
        };
        if let Some(message) = refused {
            drain(rest).await;
            return Err(Box::new(refusal(&commands, &message)));
        }
    }
    if !commands.changes.is_empty() && !gates.is_empty() {
        let mut request = GateRefs {
            plan: None,
            changes: commands.changes.clone(),
            via: RefVia::Push,
            viewer: pusher.caller(),
            rights: pusher.told(),
        };
        let gated = GatedRepo {
            id: &repo.id,
            pool: repo.pool.clone(),
        };
        let mut answer = ask_ref_gates(&state.client, &gated, &gates, &request).await;
        let mut stored = None;
        // A gate that asks for the push's commits may also just fail, because they aren't there.
        // So one has failed only once it had them. A push that only deletes brings none.
        let brings_commits = commands.changes.iter().any(|change| change.new.is_some());
        if matches!(answer, Ok(GateReply::NeedsCommits)) || answer.is_err() && brings_commits {
            // Who administers the forge gets past a gate that fails, not past one that has yet
            // to see the push.
            let kept = match Stored::store(repo, pusher, &commands, rest.by_ref()).await {
                Ok(kept) => kept,
                Err(error) => {
                    tracing::warn!(repo = %repo.id, error = %format!("{error:#}"), "a push could not be stored for the extensions that check it");
                    drain(rest).await;
                    return Err(Box::new(refusal(
                        &commands,
                        "an extension could not read this push; push it to a branch first",
                    )));
                }
            };
            answer = ask_ref_gates(&state.client, &gated, &gates, &request).await;
            stored = Some(kept);
        }
        let refused = match answer {
            Ok(GateReply::Allow) => None,
            Ok(GateReply::Veto(message)) => Some(message),
            Ok(GateReply::NeedsCommits) => {
                Some("an extension could not read this push; push it to a branch first".to_owned())
            }
            Err(error) => {
                tracing::warn!(repo = %repo.id, let_past = gets_past_failures,
                    error = %format!("{error:#}"), "a push could not be checked");
                (!gets_past_failures).then(|| "an extension could not check this push".to_owned())
            }
        };
        if let Some(mut message) = refused {
            if pusher.may_allow_main() {
                // Would the same push land once its owner allows it?
                request.rights = pusher.with_main_allowed().told();
                let allowed = ask_ref_gates(&state.client, &gated, &gates, &request).await;
                if matches!(allowed, Ok(GateReply::Allow) | Err(_)) {
                    message = format!("{message}; or {ALLOW_MAIN}");
                }
            }
            if let Some(stored) = stored {
                stored.forget().await;
            }
            drain(rest).await;
            return Err(Box::new(refusal(&commands, &message)));
        }
        if stored.is_some() {
            // The Git host has the commits, so only the commands are left to send.
            read.extend_from_slice(EMPTY_PACK);
            return Ok(Cleared {
                body: Body::from(read),
                stored,
            });
        }
    }
    let read = stream::once(async move { Ok(Bytes::from(read)) });
    Ok(Body::from_stream(read.chain(rest)).into())
}

/// A pack without objects, for a push whose commits the Git host already has.
const EMPTY_PACK: &[u8] = b"PACK\0\0\0\x02\0\0\0\0\
    \x02\x9d\x08\x82\x3b\xd8\xa8\xea\xb5\x10\xad\x6a\xc7\x5c\x82\x3c\xfd\x3e\xd3\x1e";

/// A push's commits on the Git host, under refs that only this push knows.
pub(crate) struct Stored {
    git: git_proxy::ReceivePack,
    refs: Vec<(String, String)>,
}

impl Stored {
    /// Sends the pack in `rest` with commands that create refs under [`INCOMING`] in place of
    /// the push's own.
    async fn store(
        repo: &NodeInfo,
        pusher: &Principal,
        commands: &Commands,
        mut rest: impl Stream<Item = Result<Bytes, axum::Error>> + Unpin,
    ) -> anyhow::Result<Self> {
        anyhow::ensure!(!commands.push_options, "the push has options");
        let commits: BTreeSet<&String> = commands
            .changes
            .iter()
            .filter_map(|change| change.new.as_ref())
            .collect();
        anyhow::ensure!(!commits.is_empty(), "the push brings no commits");
        let push = random_secret().context("no random numbers")?;
        let refs: Vec<(String, String)> = commits
            .into_iter()
            .enumerate()
            .map(|(index, commit)| (format!("{INCOMING}{push}/{index}"), commit.clone()))
            .collect();
        let mut head = Vec::new();
        for line in &commands.shallow {
            packet(&mut head, line.as_bytes());
        }
        let creations = refs
            .iter()
            .map(|(name, commit)| format!("{NO_COMMIT} {commit} {name}"));
        head.extend(ref_commands(creations));
        // The pack can only be read once, and the request must own what it sends.
        let (sender, receiver) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(1);
        let feed = async move {
            while let Some(chunk) = rest.next().await {
                let chunk = chunk.map_err(std::io::Error::other);
                let last = chunk.is_err();
                if sender.send(chunk).await.is_err() || last {
                    break;
                }
            }
        };
        let receiver = stream::unfold(receiver, |mut receiver| async {
            Some((receiver.recv().await?, receiver))
        });
        let git = git_proxy::ReceivePack::new(repo, pusher)?;
        let body = stream::once(async move { Ok(Bytes::from(head)) }).chain(receiver);
        let ((), answer) = tokio::join!(feed, git.send(reqwest::Body::wrap_stream(body)));
        let answer = answer?;
        let taken = refs
            .iter()
            .all(|(name, _)| answer.contains(&format!("ok {name}")));
        anyhow::ensure!(taken, "the Git host answered {}", answer.escape_debug());
        Ok(Self { git, refs })
    }

    /// Deletes the refs. One that stays is harmless: nothing lists it.
    pub(crate) async fn forget(self) {
        let deletions = self
            .refs
            .iter()
            .map(|(name, commit)| format!("{commit} {NO_COMMIT} {name}"));
        if let Err(error) = self.git.send(ref_commands(deletions).into()).await {
            tracing::warn!(error = %format!("{error:#}"), "could not delete a push's stored commits");
        }
    }
}

/// The ref commands of a push of the gateway's own.
fn ref_commands(commands: impl Iterator<Item = String>) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, mut command) in commands.enumerate() {
        if index == 0 {
            command.push_str("\0 report-status agent=tartan");
        }
        packet(&mut out, command.as_bytes());
    }
    out.extend_from_slice(b"0000");
    out
}

/// Reads what is left of a refused push: Git reads the answer only once it has sent it all.
async fn drain(mut rest: impl Stream<Item = Result<Bytes, axum::Error>> + Unpin) {
    while let Some(Ok(_)) = rest.next().await {}
}

/// The commands at the start of a receive-pack request and how many bytes they take, or `None`
/// until all have arrived.
fn parse(mut read: &[u8]) -> Result<Option<(Commands, usize)>, &'static str> {
    let arrived = read.len();
    const MALFORMED: &str = "the push is malformed";
    let mut commands = Commands::default();
    let mut first = true;
    loop {
        let Some((length, after)) = read.split_first_chunk::<4>() else {
            return Ok(None);
        };
        let length = std::str::from_utf8(length)
            .ok()
            .and_then(|digits| usize::from_str_radix(digits, 16).ok())
            .ok_or(MALFORMED)?;
        if length == 0 {
            return Ok(Some((commands, arrived - after.len())));
        }
        let length = length.checked_sub(4).ok_or(MALFORMED)?;
        let Some((line, next)) = after.split_at_checked(length) else {
            return Ok(None);
        };
        read = next;
        let line = std::str::from_utf8(line).map_err(|_| "ref names must be UTF-8")?;
        let line = line.strip_suffix('\n').unwrap_or(line);
        if line.starts_with("shallow ") {
            commands.shallow.push(line.to_owned());
            continue;
        }
        let line = match line.split_once('\0') {
            Some((line, capabilities)) if first => {
                for capability in capabilities.split(' ') {
                    commands.report |= matches!(capability, "report-status" | "report-status-v2");
                    commands.side_band |= capability == "side-band-64k";
                    commands.push_options |= capability == "push-options";
                }
                line
            }
            Some(_) => return Err(MALFORMED),
            None => line,
        };
        first = false;
        // Anything else, such as a push certificate, could hide the refs it moves.
        let [old, new, ref_name] = line.splitn(3, ' ').collect::<Vec<_>>()[..] else {
            return Err("this repository takes only plain pushes");
        };
        let commit = |id: &str| -> Result<Option<String>, &'static str> {
            if id.len() != 40 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("this repository takes only plain pushes");
            }
            Ok((id != NO_COMMIT).then(|| id.to_owned()))
        };
        commands.changes.push(RefChange {
            ref_name: ref_name.to_owned(),
            old: commit(old)?,
            new: commit(new)?,
        });
    }
}

fn packet(out: &mut Vec<u8>, data: &[u8]) {
    out.extend_from_slice(format!("{:04x}", data.len() + 4).as_bytes());
    out.extend_from_slice(data);
}

/// Git's answer to a push whose every ref is refused.
fn refusal(commands: &Commands, message: &str) -> Response {
    if !commands.report {
        return (StatusCode::FORBIDDEN, format!("{message}\n")).into_response();
    }
    let mut report = Vec::new();
    packet(&mut report, b"unpack ok\n");
    for change in &commands.changes {
        let line = format!("ng {} {message}\n", change.ref_name);
        packet(&mut report, line.as_bytes());
    }
    report.extend_from_slice(b"0000");
    let mut body = report;
    if commands.side_band {
        let report = std::mem::take(&mut body);
        // Band 1 carries the report. A packet holds at most 65520 bytes.
        for part in report.chunks(65_515) {
            packet(&mut body, &[&[1], part].concat());
        }
        body.extend_from_slice(b"0000");
    }
    (
        [
            (
                header::CONTENT_TYPE,
                "application/x-git-receive-pack-result",
            ),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::Rights;
    use crate::repo_rights::Reach;

    #[test]
    fn tartan_notes_are_reserved() {
        for name in [
            "refs/notes",
            "refs/notes/tartan",
            "refs/notes/tartan/agent",
            "refs/notes/tartan/agent/sub",
        ] {
            assert!(reserved(name));
        }
        assert!(!reserved("refs/notes/tartan-other"));
        assert!(!reserved("refs/heads/tartan"));
    }

    fn line(text: &str) -> String {
        format!("{:04x}{text}", text.len() + 4)
    }

    #[test]
    fn only_a_person_gets_past_a_gate_that_fails() {
        let session = |kind| PrincipalKind::Session {
            id: "s".to_owned(),
            kind,
        };
        let token = PrincipalKind::Token {
            id: "t".to_owned(),
            repos: None,
            tool_grant: None,
        };
        let pusher = |kind, admin| Principal {
            account: "acct_alice".to_owned(),
            name: None,
            did: None,
            references: Vec::new(),
            kind,
            rights: Rights {
                admin,
                ..Rights::ALL
            },
            owner: true,
            reach: Reach::FULL,
            permissions: Permissions::default(),
        };
        assert!(gets_past_failures(&pusher(session(SessionKind::Cli), true)));
        assert!(!gets_past_failures(&pusher(
            session(SessionKind::Cli),
            false
        )));
        assert!(!gets_past_failures(&pusher(
            session(SessionKind::Mcp),
            true
        )));
        assert!(!gets_past_failures(&pusher(token, true)));
    }

    #[test]
    fn commands_are_read_once_they_have_all_arrived() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let request = [
            line(&format!("shallow {a}")),
            line(&format!(
                "{a} {b} refs/heads/main\0 report-status side-band-64k agent=git"
            )),
            line(&format!("{NO_COMMIT} {b} refs/heads/new\n")),
            line(&format!("{a} {NO_COMMIT} refs/tags/old")),
            "0000PACK".to_owned(),
        ]
        .concat();
        let end = request.len() - 4;
        for cut in 0..end {
            assert_eq!(parse(&request.as_bytes()[..cut]), Ok(None), "{cut}");
        }
        let (commands, length) = parse(request.as_bytes()).expect("valid").expect("all");
        assert_eq!(length, end);
        assert!(commands.report && commands.side_band);
        let change = |name: &str, old: Option<&str>, new: Option<&str>| RefChange {
            ref_name: name.to_owned(),
            old: old.map(str::to_owned),
            new: new.map(str::to_owned),
        };
        assert_eq!(
            commands.changes,
            [
                change("refs/heads/main", Some(&a), Some(&b)),
                change("refs/heads/new", None, Some(&b)),
                change("refs/tags/old", Some(&a), None),
            ]
        );
        assert_eq!(parse(b"0000"), Ok(Some((Commands::default(), 4))));
    }

    #[test]
    fn people_push_what_their_permissions_allow() {
        let mirrored = BTreeSet::from(["release/*".to_owned()]);
        let refused = |permissions: &[&str], refs: &[&str]| {
            let changes: Vec<RefChange> = refs
                .iter()
                .map(|name| RefChange {
                    ref_name: (*name).to_owned(),
                    old: None,
                    new: None,
                })
                .collect();
            against_permissions(&Permissions::from_names(permissions), &changes, &mirrored)
        };
        let contributor = [BRANCHES_PUSH];
        assert_eq!(refused(&contributor, &["refs/heads/fix"]), None);
        for name in [
            MAIN,
            "refs/heads/release/1",
            "refs/tags/v1",
            "refs/pulls/1/head",
            "refs/notes/x",
        ] {
            assert!(
                refused(&contributor, &["refs/heads/fix", name]).is_some(),
                "{name}"
            );
        }
        assert_eq!(refused(&[TAGS_PUSH], &["refs/tags/v1"]), None);
        assert!(refused(&[TAGS_PUSH], &["refs/heads/fix"]).is_some());
        let trusted = [BRANCHES_PUSH, BUILDS_TRUSTED];
        assert_eq!(refused(&trusted, &["refs/heads/release/1"]), None);
        assert!(refused(&trusted, &[MAIN]).is_some());
    }

    #[test]
    fn what_could_hide_a_ref_is_refused() {
        for request in [
            line("push-cert\0report-status"),
            line("certificate version 0.1"),
            line(&format!("{} main", "a".repeat(40))),
            "zzzz".to_owned(),
            "0003".to_owned(),
        ] {
            assert!(parse(request.as_bytes()).is_err(), "{request}");
        }
    }
}
