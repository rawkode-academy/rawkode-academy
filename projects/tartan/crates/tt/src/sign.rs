//! Signing a Git payload (design D7, *Signing*).
//!
//! `tt` reads the payload (at most 16 MiB, always to the end of standard input), refuses unless
//! `gpg.format` is `x509` in Git's environment, chooses the account, builds the record with a
//! fresh salt, writes it alone in one `applyWrites` (or queues it), writes the six-line
//! signature to standard output and `BEGIN_SIGNING` then `SIG_CREATED` to the status
//! descriptor, and then drains the queue if its lock is free. It never prompts and never opens
//! a browser: Git shows its standard error only when signing fails.

use std::io::Read as _;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use tartan_atproto::Mode;
use tartan_atproto::did::Did;
use tartan_atproto::signature::block::SignatureBlock;
use tartan_atproto::signature::record::{Salt, SignatureRecord, created_at_now};
use tartan_atproto::signature::tid::Tid;

use crate::config::{Config, Offline};
use crate::ctx::Ctx;
use crate::gpg::StatusWriter;
use crate::oauth::{self, RefreshFailure, SigningSession};
use crate::pds::{self, Create, WRITE_TIMEOUT, WriteOutcome};
use crate::queue::{self, Entry, Queue};
use crate::state;

/// The largest payload `tt` signs.
pub const MAX_PAYLOAD: usize = 16 * 1024 * 1024;

/// Minimum timeout granted to a 401 refresh-and-retry write so an expired token never starves
/// the retry down to zero.
const MIN_RETRY_TIMEOUT: Duration = Duration::from_secs(5);

/// The message for a repository not set up for `tt` as its x509 program.
pub const FORMAT_MESSAGE: &str =
    "tt is Git's x509 program; set gpg.format=x509 (run `tt git setup`)";

/// Reads standard input to its end, keeping at most [`MAX_PAYLOAD`] bytes. `None` when it was
/// longer.
pub fn read_payload() -> Option<Vec<u8>> {
    let mut payload = Vec::new();
    let mut stdin = std::io::stdin().lock();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut too_long = false;
    loop {
        match stdin.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if payload.len() + read > MAX_PAYLOAD {
                    too_long = true;
                } else if !too_long {
                    payload.extend_from_slice(&chunk[..read]);
                }
            }
        }
    }
    (!too_long).then_some(payload)
}

/// Chooses the signing account for Git's key argument (design D16).
pub fn choose_account(ctx: &Ctx, config: &Config, key: &str) -> Result<String> {
    let key = key.trim();
    if key.starts_with("did:") {
        Did::parse(key, ctx.mode).map_err(|error| anyhow!("{key}: {error}"))?;
        return Ok(key.to_owned());
    }
    if let Some(did) = &config.file.default_signing_did {
        return Ok(did.clone());
    }
    let index = state::index(&ctx.dirs)?;
    let mut dids = index.signing.keys();
    match (dids.next(), dids.next()) {
        (Some(only), None) => Ok(only.clone()),
        (None, _) => bail!(
            "no signing session — run `tt login --signing` (and `tt git setup` to set \
             user.signingKey)"
        ),
        (Some(_), Some(_)) => bail!(
            "several signing sessions and no default signing DID; set user.signingKey to the DID \
             to sign as (`tt git setup --did <DID>`)"
        ),
    }
}

/// Git's (or Jujutsu's) sign call: returns the process exit code.
#[tracing::instrument(skip(ctx), fields(status_fd))]
pub async fn git_sign(ctx: &Ctx, status_fd: i32, key: &str) -> i32 {
    let status = StatusWriter::new(status_fd);
    let payload = read_payload();
    // Only enforce gpg.format=x509 when invoked by Git; standalone gpgsm callers such as Jujutsu
    // (`jj` with `signing.backend = "gpgsm"`) do not use Git's gpg.format setting.
    if crate::git::invoked_by_git() {
        match crate::git::config_get("gpg.format") {
            Ok(Some(format)) if format.eq_ignore_ascii_case("x509") => {}
            _ => {
                eprintln!("{FORMAT_MESSAGE}");
                state::record_failure(&ctx.dirs, None, FORMAT_MESSAGE);
                return 1;
            }
        }
    }
    let Some(payload) = payload else {
        eprintln!("tt: the payload is larger than 16 MiB; tt does not sign it");
        return 1;
    };
    match sign(ctx, key, &payload).await {
        Ok(signed) => {
            print!("{}", signed.block.write());
            use std::io::Write as _;
            let _ = std::io::stdout().flush();
            if !status.line("BEGIN_SIGNING")
                || !status.line(&format!(
                    "SIG_CREATED D 0 8 00 {} {}",
                    signed.created_unix,
                    signed.block.uri()
                ))
            {
                state::record_failure(&ctx.dirs, None, "failed to write status lines to status-fd");
                return 1;
            }
            if let Some(note) = signed.queued {
                state::record_failure(&ctx.dirs, Some(signed.block.did.as_str()), &note);
            } else {
                state::clear_failure(&ctx.dirs);
            }
            0
        }
        Err(error) => {
            let message = format!("tt: {error:#}");
            eprintln!("{message}");
            state::record_failure(&ctx.dirs, None, &message);
            1
        }
    }
}

/// A signature made.
pub struct Signed {
    /// The block.
    pub block: SignatureBlock,
    /// The signing time (Unix seconds).
    pub created_unix: i64,
    /// Why the record was queued, when it was.
    pub queued: Option<String>,
}

/// Signs `payload` as the account `key` chooses.
#[tracing::instrument(skip(ctx, payload), fields(payload_bytes = payload.len()))]
pub async fn sign(ctx: &Ctx, key: &str, payload: &[u8]) -> Result<Signed> {
    submit(ctx, key, payload, Purpose::Git).await
}

/// A release signature is immediately presented to the verifier. An offline
/// record would have no usable proof and must never enter the Git signing queue.
pub async fn release(ctx: &Ctx, did: &str, payload: &[u8]) -> Result<SignatureBlock> {
    if !did.is_empty() {
        Did::parse(did, ctx.mode)?;
    }
    Ok(submit(ctx, did, payload, Purpose::Release).await?.block)
}

#[derive(Clone, Copy)]
enum Purpose {
    Git,
    Release,
}

async fn submit(ctx: &Ctx, key: &str, payload: &[u8], purpose: Purpose) -> Result<Signed> {
    let config = Config::load(&ctx.dirs.config)?;
    let did = choose_account(ctx, &config, key)?;
    let session = SigningSession::load(ctx, &did)?.ok_or_else(|| {
        anyhow!("no signing session for {did} — run `tt login --signing --handle <handle or DID>`")
    })?;

    let salt = Salt::generate().map_err(|_| anyhow!("the operating system's RNG failed"))?;
    let created_at = created_at_now();
    let created_unix = jacquard_common::deps::chrono::DateTime::parse_from_rfc3339(&created_at)
        .map(|time| time.timestamp())
        .unwrap_or_default();
    let record = match purpose {
        Purpose::Git => SignatureRecord::for_git(payload, &salt, created_at),
        Purpose::Release => SignatureRecord::for_release(payload, &salt, created_at),
    };
    let cid = record.cid();
    let rkey = Tid::now();
    let parsed_did = Did::parse(&did, mode_for(ctx))?;
    let block = SignatureBlock {
        did: parsed_did,
        rkey: rkey.clone(),
        cid,
        salt,
    };
    let entry = Entry {
        did: did.clone(),
        rkey: rkey.as_str().to_owned(),
        record: record.to_json(),
        cid: cid.to_string(),
        state: "unconfirmed".to_owned(),
        queued_at: state::now_ms(),
    };
    let queue = Queue::new(ctx, &did);
    let offline = matches!(purpose, Purpose::Git).then_some(config.file.sign.offline);
    let started = tokio::time::Instant::now();

    // A rate-limit or back-off window: queue at once, without contacting the PDS.
    if let Some((until, reason)) = queue.windows().open(state::now_ms()) {
        let note = format!(
            "the record for {} was queued without contacting the PDS ({reason}, until {})",
            block.uri(),
            format_time(until)
        );
        return queue_or_fail(&queue, &entry, offline, note).map(|queued| Signed {
            block,
            created_unix,
            queued: Some(queued),
        });
    }

    let session =
        match tokio::time::timeout(WRITE_TIMEOUT, oauth::fresh_session(ctx, session)).await {
            Ok(Ok(session)) => session,
            Ok(Err(RefreshFailure::Authorization(message))) => bail!("{message}"),
            Ok(Err(RefreshFailure::Transient(message))) => {
                let _ = queue.back_off(&message);
                let note = format!("the record for {} was queued: {message}", block.uri());
                return queue_or_fail(&queue, &entry, offline, note).map(|queued| Signed {
                    block,
                    created_unix,
                    queued: Some(queued),
                });
            }
            Err(_) => {
                let message =
                    format!("refreshing the signing session timed out after {WRITE_TIMEOUT:?}");
                let _ = queue.back_off(&message);
                let note = format!("the record for {} was queued: {message}", block.uri());
                return queue_or_fail(&queue, &entry, offline, note).map(|queued| Signed {
                    block,
                    created_unix,
                    queued: Some(queued),
                });
            }
        };
    let resolver = ctx.resolver()?;
    let create = Create {
        rkey: entry.rkey.clone(),
        value: entry.record.clone(),
    };
    let mut session = session;
    let initial_timeout = WRITE_TIMEOUT
        .saturating_sub(started.elapsed())
        .max(MIN_RETRY_TIMEOUT);
    let mut outcome = pds::apply_writes(
        &resolver,
        &mut session,
        std::slice::from_ref(&create),
        initial_timeout,
    )
    .await;
    if let WriteOutcome::Unauthorized(_) = outcome {
        // The access token was refused before its stated expiry: refresh once and retry with
        // its own bounded timeout so a slow initial attempt cannot starve the retry to zero.
        session =
            match tokio::time::timeout(WRITE_TIMEOUT, oauth::force_refresh(ctx, session)).await {
                Ok(Ok(session)) => session,
                Ok(Err(RefreshFailure::Authorization(message))) => bail!("{message}"),
                Ok(Err(RefreshFailure::Transient(message))) => {
                    let _ = queue.back_off(&message);
                    let note = format!("the record for {} was queued: {message}", block.uri());
                    return queue_or_fail(&queue, &entry, offline, note).map(|queued| Signed {
                        block,
                        created_unix,
                        queued: Some(queued),
                    });
                }
                Err(_) => {
                    let message =
                        format!("refreshing the signing session timed out after {WRITE_TIMEOUT:?}");
                    let _ = queue.back_off(&message);
                    let note = format!("the record for {} was queued: {message}", block.uri());
                    return queue_or_fail(&queue, &entry, offline, note).map(|queued| Signed {
                        block,
                        created_unix,
                        queued: Some(queued),
                    });
                }
            };
        let retry_timeout = WRITE_TIMEOUT
            .saturating_sub(started.elapsed())
            .max(MIN_RETRY_TIMEOUT);
        outcome = pds::apply_writes(
            &resolver,
            &mut session,
            std::slice::from_ref(&create),
            retry_timeout,
        )
        .await;
    }
    let _ = session.save_if_unchanged(ctx);
    let queued = match outcome {
        WriteOutcome::Written(results) => {
            let expected = (block.uri(), entry.cid.clone());
            if results.first() != Some(&expected) {
                bail!(
                    "the PDS stored the record as {:?}, not {} with CID {}; the signature would \
                     not verify",
                    results.first(),
                    expected.0,
                    expected.1
                );
            }
            None
        }
        WriteOutcome::RateLimited(reset) => {
            let _ = queue.rate_limited(reset);
            Some(format!(
                "the record for {} was queued: the PDS's rate limit",
                block.uri()
            ))
        }
        WriteOutcome::Unreachable(reason) => {
            let _ = queue.back_off(&reason);
            Some(format!(
                "the record for {} was queued: {reason}",
                block.uri()
            ))
        }
        WriteOutcome::ServerError(reason) => Some(format!(
            "the record for {} was queued: {reason}",
            block.uri()
        )),
        WriteOutcome::Unauthorized(reason) => {
            bail!("{reason}; the signing session was refused — run `tt login --signing`")
        }
        WriteOutcome::Refused(reason) => bail!("the PDS refused the signature record: {reason}"),
    };
    if let Some(note) = queued {
        return queue_or_fail(&queue, &entry, offline, note).map(|queued| Signed {
            block,
            created_unix,
            queued: Some(queued),
        });
    }

    let signed = Signed {
        block,
        created_unix,
        queued: None,
    };
    if matches!(purpose, Purpose::Release) {
        return Ok(signed);
    }

    // Written: drain what waits, with what remains of the time, if nobody else is.
    if let Ok(Some(lock)) = queue.try_lock()
        && lock.read().is_ok_and(|entries| !entries.is_empty())
    {
        let deadline = started + WRITE_TIMEOUT;
        let _ = queue::drain(ctx, &lock, Some(session), deadline).await;
    }
    Ok(signed)
}

fn queue_or_fail(
    queue: &Queue,
    entry: &Entry,
    offline: Option<Offline>,
    note: String,
) -> Result<String> {
    let Some(offline) = offline else {
        bail!(
            "release signing needs a live PDS record. {}",
            note.replace("was queued", "could not be confirmed")
        );
    };
    if offline == Offline::Fail {
        bail!("{note}; sign.offline is \"fail\", so signing failed");
    }
    let lock = queue.lock()?;
    lock.append(entry)?;
    Ok(note)
}

fn mode_for(ctx: &Ctx) -> Mode {
    ctx.mode
}

/// A Unix-millisecond time as `YYYY-MM-DD HH:MM UTC`.
pub fn format_time(ms: i64) -> String {
    jacquard_common::deps::chrono::DateTime::from_timestamp_millis(ms)
        .map(|time| time.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| ms.to_string())
}
