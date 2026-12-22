//! Asks a repository's extensions before a push reaches the Git host. When an installation
//! gates `ref.update`, the gateway reads the ref commands at the start of a `git-receive-pack`
//! request, asks, and either forwards the whole request or answers it itself, in Git's own
//! format, so `git push` shows the reason beside each ref.
//!
//! A push that an extension could not check is refused, except for people who administer the
//! forge: the configuration that installs a broken extension lives on `main`, so somebody has to
//! be able to push the fix.

use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::{Stream, StreamExt, stream};
use tartan_forge::{GateRefs, GatedRepo, NodeInfo, RefChange, RefVia, ask_ref_gates, ref_gates};

use crate::ApiError;
use crate::access::Principal;
use crate::gateway::GatewayState;

/// The most bytes of ref commands read before asking.
const COMMANDS_MAX: usize = 4 * 1024 * 1024;
const NO_COMMIT: &str = "0000000000000000000000000000000000000000";

/// The ref commands of a push, and what its client understands.
#[derive(Debug, Default, PartialEq, Eq)]
struct Commands {
    changes: Vec<RefChange>,
    report: bool,
    side_band: bool,
}

/// The body to forward, or the answer to a push that may not land.
pub(crate) async fn ask(
    state: &GatewayState,
    repo: &NodeInfo,
    pusher: &Principal,
    headers: &HeaderMap,
    body: Body,
) -> Result<Body, Box<Response>> {
    let failed = |error: anyhow::Error| Box::new(ApiError::Unavailable(error).into_response());
    let gates = match ref_gates(&state.client, &repo.id).await {
        Ok(gates) if gates.is_empty() => return Ok(body),
        Ok(gates) => gates,
        Err(error) if pusher.rights.admin => {
            tracing::warn!(repo = %repo.id, error = %format!("{error:#}"), "an administrator's push was not checked");
            return Ok(body);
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
    let commands = loop {
        match parse(&read) {
            Ok(Some(commands)) => break commands,
            Ok(None) if read.len() <= COMMANDS_MAX => {}
            Ok(None) => return Err(unreadable("this push names too many refs")),
            Err(message) => return Err(unreadable(message)),
        }
        match rest.next().await {
            Some(Ok(chunk)) => read.extend_from_slice(&chunk),
            Some(Err(_)) | None => return Err(unreadable("the push ended early")),
        }
    };
    // Git first sends an empty request to see whether its credentials are taken.
    if !commands.changes.is_empty() {
        let request = GateRefs {
            plan: None,
            changes: commands.changes.clone(),
            via: RefVia::Push,
            viewer: pusher.caller(),
            rights: pusher
                .rights
                .names()
                .into_iter()
                .map(str::to_owned)
                .collect(),
        };
        let gated = GatedRepo {
            id: &repo.id,
            pool: repo.pool.clone(),
        };
        let refused = match ask_ref_gates(&state.client, &gated, &gates, &request).await {
            Ok(refused) => refused,
            Err(error) => {
                tracing::warn!(repo = %repo.id, admin = pusher.rights.admin,
                    error = %format!("{error:#}"), "a push could not be checked");
                (!pusher.rights.admin).then(|| "an extension could not check this push".to_owned())
            }
        };
        if let Some(message) = refused {
            drain(rest).await;
            return Err(Box::new(refusal(&commands, &message)));
        }
    }
    let read = stream::once(async move { Ok(Bytes::from(read)) });
    Ok(Body::from_stream(read.chain(rest)))
}

/// Reads what is left of a refused push: Git reads the answer only once it has sent it all.
async fn drain(mut rest: impl Stream<Item = Result<Bytes, axum::Error>> + Unpin) {
    while let Some(Ok(_)) = rest.next().await {}
}

/// The commands at the start of a receive-pack request, or `None` until all have arrived.
fn parse(mut read: &[u8]) -> Result<Option<Commands>, &'static str> {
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
            return Ok(Some(commands));
        }
        let length = length.checked_sub(4).ok_or(MALFORMED)?;
        let Some((line, next)) = after.split_at_checked(length) else {
            return Ok(None);
        };
        read = next;
        let line = std::str::from_utf8(line).map_err(|_| "ref names must be UTF-8")?;
        let line = line.strip_suffix('\n').unwrap_or(line);
        if line.starts_with("shallow ") {
            continue;
        }
        let line = match line.split_once('\0') {
            Some((line, capabilities)) if first => {
                for capability in capabilities.split(' ') {
                    commands.report |= matches!(capability, "report-status" | "report-status-v2");
                    commands.side_band |= capability == "side-band-64k";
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

    fn line(text: &str) -> String {
        format!("{:04x}{text}", text.len() + 4)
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
        let commands = parse(request.as_bytes()).expect("valid").expect("all");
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
        assert_eq!(parse(b"0000"), Ok(Some(Commands::default())));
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
