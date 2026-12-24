//! `tt login --signing`, `tt git setup|undo|flush`, and `tt signature revoke|recheck`.
//! Git/Jujutsu's `gpgsm` signing argv is handled in [`crate::sign`] and [`crate::verify`].

use anyhow::{Context as _, Result, anyhow, bail};
use reqwest::Method;
use serde_json::json;
use tartan_atproto::did::Did;
use tartan_atproto::signature::COLLECTION;
use tartan_atproto::signature::git::{
    HashAlgorithm, SignatureClass, classify, extract_commit, extract_tag,
};

use crate::account;
use crate::cli::{
    ClientChoice, GitArgs, GitCommand, RecheckArgs, RevokeArgs, SignatureArgs, SignatureCommand,
};
use crate::config::Config;
use crate::ctx::Ctx;
use crate::forge::{self, Forge};
use crate::oauth::{self, ClientSpec, SigningSession, Who};
use crate::pds::{self, WriteOutcome};
use crate::queue::{self, Queue};
use crate::setup::{self, SetupRequest};
use crate::sign::format_time;
use crate::state;

/// Parameters for a signing-only OAuth login (`tt login --signing` or first-run `tt git setup`).
pub struct SigningLoginOpts<'a> {
    /// `--handle`.
    pub handle: Option<&'a str>,
    /// `--forge`.
    pub forge: Option<&'a str>,
    /// `--client`.
    pub client: Option<ClientChoice>,
    /// `--client-metadata-url`.
    pub client_metadata_url: Option<&'a str>,
    /// `--no-open`.
    pub no_open: bool,
    /// `--port`.
    pub port: Option<u16>,
    /// `--set-default`.
    pub set_default: bool,
}

/// `tt git setup|undo|flush`.
pub async fn run_git(ctx: &Ctx, args: GitArgs) -> Result<i32> {
    match args.command {
        GitCommand::Setup(setup_args) => {
            let request = SetupRequest {
                global: setup_args.global,
                did: setup_args.did.clone(),
                program: setup_args.program.clone(),
                no_tags: setup_args.no_tags,
                verify_only: setup_args.verify_only,
                hook: setup_args.hook,
                hooks_path_ok: setup_args.hooks_path_ok,
            };
            setup::setup(ctx, request, || async {
                let mut config = Config::load(&ctx.dirs.config)?;
                let opts = SigningLoginOpts {
                    handle: setup_args.handle.as_deref(),
                    forge: setup_args.forge.as_deref(),
                    client: setup_args.client,
                    client_metadata_url: setup_args.client_metadata_url.as_deref(),
                    no_open: setup_args.no_open,
                    port: setup_args.port,
                    set_default: setup_args.set_default,
                };
                login_signing(ctx, &mut config, &opts).await
            })
            .await?;
            Ok(0)
        }
        GitCommand::Undo(undo_args) => {
            setup::undo(undo_args.global)?;
            Ok(0)
        }
        GitCommand::Flush(flush_args) => flush(ctx, flush_args.hook).await,
        GitCommand::Credential { operation } => {
            crate::git_sign_in::credential(ctx, &operation).await
        }
    }
}

/// `tt signature revoke|recheck`.
pub async fn run_signature(ctx: &Ctx, args: SignatureArgs) -> Result<i32> {
    match args.command {
        SignatureCommand::Revoke(revoke) => revoke_signature(ctx, revoke).await,
        SignatureCommand::Recheck(recheck) => recheck_signature(ctx, recheck).await,
    }
}

/// `tt login --signing`: returns the DID signed in.
pub async fn login_signing(
    ctx: &Ctx,
    config: &mut Config,
    args: &SigningLoginOpts<'_>,
) -> Result<String> {
    let client = match (args.client, args.client_metadata_url) {
        (choice, hosted) if choice.is_some() || hosted.is_some() => {
            account::client_spec(ctx, choice, hosted, "")?
        }
        _ => {
            let Some(forge) = forge::choose(ctx, args.forge, config)? else {
                bail!("no forge configured: run `tt login --forge <url>` or pass `--forge`");
            };
            ClientSpec::Forge { forge }
        }
    };
    let who = match args.handle {
        Some(text) if text.trim().starts_with("did:") => Who::Did(text.trim().to_owned()),
        Some(text) => Who::Handle(text.to_owned()),
        None => default_who(ctx, config, args.forge)?,
    };
    account::signing_login(
        ctx,
        config,
        who.clone(),
        client,
        args.port,
        args.no_open,
        args.set_default,
    )
    .await?;
    let config = Config::load(&ctx.dirs.config)?;
    let index = state::index(&ctx.dirs)?;
    // The DID just stored: the named one, else the newest session.
    Ok(match who {
        Who::Did(did) => did,
        Who::Handle(_) => index
            .signing
            .iter()
            .max_by_key(|(_, entry)| entry.created_at)
            .map(|(did, _)| did.clone())
            .or(config.file.default_signing_did)
            .unwrap_or_default(),
    })
}

/// Who `tt login --signing` signs in as without `--handle`: the forge session's DID, else the
/// default signing DID.
fn default_who(ctx: &Ctx, config: &Config, forge: Option<&str>) -> Result<Who> {
    let index = state::index(&ctx.dirs)?;
    if let Some(origin) = forge::choose(ctx, forge, config)?
        && let Some(entry) = index.forges.get(&origin)
        && !entry.did.is_empty()
    {
        return Ok(Who::Did(entry.did.clone()));
    }
    if let Some(did) = &config.file.default_signing_did {
        return Ok(Who::Did(did.clone()));
    }
    bail!("whom to sign in as? Pass `--handle <handle or DID>`");
}

/// `tt git flush [--hook]`.
async fn flush(ctx: &Ctx, hook: bool) -> Result<i32> {
    let dids = Queue::queued_dids(ctx);
    let mut remaining_total = 0;
    let deadline = tokio::time::Instant::now() + queue::FLUSH_TIME;
    for did in dids {
        let queue = Queue::new(ctx, &did);
        let lock = queue.lock()?;
        let session = SigningSession::load(ctx, &did).ok().flatten();
        let drained = queue::drain(ctx, &queue, &lock, session, deadline).await?;
        drop(lock);
        if drained.published > 0 {
            println!(
                "Published {} signature record(s) of {did}.",
                drained.published
            );
        }
        if drained.replaced > 0 {
            eprintln!(
                "tt: {} queued record(s) of {did} were replaced by other records; their signatures \
                 cannot verify (see `tt status`)",
                drained.replaced
            );
        }
        if drained.remaining > 0 {
            remaining_total += drained.remaining;
            let when = drained
                .retry_at
                .map(|at| format!("; retry after {}", format_time(at)))
                .unwrap_or_default();
            eprintln!(
                "tt: {} signature record(s) of {did} remain queued: {}{when}",
                drained.remaining,
                drained.reason.as_deref().unwrap_or("unknown reason")
            );
        }
    }
    warn_expiring(ctx);
    if remaining_total == 0 {
        if !hook {
            println!("The signing queue is empty.");
        }
        return Ok(0);
    }
    Ok(if hook { 0 } else { 1 })
}

/// Warns when a signing session has fewer than two days left.
fn warn_expiring(ctx: &Ctx) {
    let Ok(index) = state::index(&ctx.dirs) else {
        return;
    };
    let now = state::now_ms();
    for (did, entry) in &index.signing {
        if entry.ends_at() - now < 2 * 24 * 60 * 60 * 1000 {
            eprintln!(
                "tt: the signing session of {did} ends by {}; run `tt login --signing` before then",
                format_time(entry.ends_at())
            );
        }
    }
}

/// A record named by `tt signature revoke`.
struct Target {
    did: String,
    rkey: String,
    cid: Option<String>,
}

/// Detects the Git object hash algorithm from an object ID's hex length (64 = SHA-256, 40 = SHA-1).
pub(crate) fn hash_algorithm_for_oid(oid: &str) -> HashAlgorithm {
    if oid.len() == 64 && oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        HashAlgorithm::Sha256
    } else {
        HashAlgorithm::Sha1
    }
}

/// Extracts a signature block from raw commit or tag bytes, selecting `gpgsig` vs `gpgsig-sha256`
/// based on the object ID's length.
pub(crate) fn extract_object_signature(
    target_label: &str,
    kind: &str,
    oid: &str,
    raw: &[u8],
) -> Result<Vec<u8>> {
    let extracted = match kind.trim() {
        "commit" => extract_commit(raw, hash_algorithm_for_oid(oid.trim()))
            .map_err(|_| anyhow!("{target_label} carries more than one signature"))?,
        "tag" => extract_tag(raw),
        other => bail!("{target_label} is a {other}, not a commit or tag"),
    };
    extracted
        .signature
        .ok_or_else(|| anyhow!("{target_label} is not signed"))
}

fn parse_target(ctx: &Ctx, target: &str) -> Result<Target> {
    if let Some(rest) = target.strip_prefix("at://") {
        let parts: Vec<&str> = rest.split('/').collect();
        let [did, collection, rkey] = parts[..] else {
            bail!("{target} is not a signature record URI");
        };
        if collection != COLLECTION {
            bail!("{target} is not in {COLLECTION}");
        }
        Did::parse(did, ctx.mode).map_err(|error| anyhow!("{did}: {error}"))?;
        return Ok(Target {
            did: did.to_owned(),
            rkey: rkey.to_owned(),
            cid: None,
        });
    }
    let oid = crate::git::run(&["rev-parse", "--verify", &format!("{target}^{{object}}")])
        .with_context(|| {
            format!("{target} is neither an at:// URI nor an object in this repository")
        })?;
    let kind = crate::git::run(&["cat-file", "-t", target]).with_context(|| {
        format!("{target} is neither an at:// URI nor an object in this repository")
    })?;
    let raw = crate::git::run_bytes(&["cat-file", kind.trim(), target])?;
    let signature = extract_object_signature(target, kind.trim(), oid.trim(), &raw)?;
    match classify(&signature, ctx.mode) {
        SignatureClass::Tartan(block) => Ok(Target {
            did: block.did.as_str().to_owned(),
            rkey: block.rkey.as_str().to_owned(),
            cid: Some(block.cid.to_string()),
        }),
        _ => bail!("{target} does not carry a Tartan signature"),
    }
}

/// Builds the forge refresh path for `(did, rkey)`, percent-encoding both path segments so
/// `did:web:localhost%3A...` is preserved verbatim.
pub(crate) fn signature_refresh_path(did: &str, rkey: &str) -> String {
    format!(
        "/-/api/people/{}/signatures/{}/refresh",
        account::percent(did),
        account::percent(rkey),
    )
}

/// Builds the withdrawal JSON body when `own`, using a CLI session, and `cid` is known.
/// Never sends an empty `"cid": ""`.
pub(crate) fn withdraw_body(
    own: bool,
    is_token: bool,
    cid: Option<&str>,
) -> Option<serde_json::Value> {
    if !own || is_token {
        return None;
    }
    let cid = cid.filter(|c| !c.is_empty())?;
    Some(json!({"withdraw": true, "cid": cid}))
}

/// `tt signature revoke`.
async fn revoke_signature(ctx: &Ctx, args: RevokeArgs) -> Result<i32> {
    let target = parse_target(ctx, &args.target)?;
    let uri = format!("at://{}/{COLLECTION}/{}", target.did, target.rkey);

    // A record still queued was never published: drop it, no authorization needed.
    let queue = Queue::new(ctx, &target.did);
    {
        let lock = queue.lock()?;
        let entries = queue.read(&lock)?;
        if entries.iter().any(|entry| entry.rkey == target.rkey) {
            let kept: Vec<_> = entries
                .into_iter()
                .filter(|entry| entry.rkey != target.rkey)
                .collect();
            queue.rewrite(&lock, &kept)?;
            println!("Removed {uri} from the signing queue; it was never published.");
            return Ok(0);
        }
    }

    let config = Config::load(&ctx.dirs.config)?;
    let origin = forge::choose(ctx, args.forge.as_deref(), &config)?;
    let client = match (args.client, args.client_metadata_url.as_deref()) {
        (choice, hosted) if choice.is_some() || hosted.is_some() => {
            account::client_spec(ctx, choice, hosted, "")?
        }
        _ => match &origin {
            Some(forge) => ClientSpec::Forge {
                forge: forge.clone(),
            },
            None => bail!("no forge configured: pass `--forge`, or `--client localhost`"),
        },
    };
    let mut session = oauth::login(oauth::LoginRequest {
        ctx,
        who: Who::Did(target.did.clone()),
        client,
        scope: oauth::DELETE_SCOPE,
        port: args.port,
        no_open: args.no_open,
    })
    .await?;
    let resolver = ctx.resolver()?;
    let cid = match target.cid.clone() {
        Some(cid) => Some(cid),
        None => match pds::get_record(&resolver, &session.pds, &target.did, &target.rkey).await {
            pds::Lookup::Present(cid) => Some(cid),
            _ => None,
        },
    };
    let deleted = pds::delete_record(&resolver, &mut session, &target.rkey).await;
    match oauth::revoke_session(ctx, &session).await {
        Ok(_) => {}
        Err(error) => eprintln!("tt: the one-off authorization could not be revoked: {error:#}"),
    }
    match deleted {
        WriteOutcome::Written(_) => println!("Deleted {uri}."),
        other => bail!("the record could not be deleted: {other:?}"),
    }

    let Some(origin) = origin else {
        return Ok(0);
    };
    let forge = Forge::new(ctx, &origin)?;
    let Some(credential) = forge.credential().cloned() else {
        println!("Not signed in to a forge; run `tt login` to withdraw it on a forge too.");
        return Ok(0);
    };
    let me = forge.me().await.ok();
    let own = me
        .as_ref()
        .and_then(|me| me.did.as_deref())
        .is_some_and(|did| did == target.did);
    let path = signature_refresh_path(&target.did, &target.rkey);
    let body = withdraw_body(own, credential.is_token(), cid.as_deref());
    match forge.send(Method::POST, &path, body.as_ref()).await {
        Ok(_) if body.is_some() => println!("Withdrew the signature on {origin}."),
        Ok(_) => println!("Asked {origin} to re-prove the record."),
        Err(error) if body.is_none() && error.status == Some(reqwest::StatusCode::NOT_FOUND) => {
            println!("{origin} does not rely on that record; nothing to re-prove there.");
        }
        Err(error) => {
            eprintln!("tt: {origin} could not be told: {error}");
            return Ok(1);
        }
    }
    if own && credential.is_token() {
        println!(
            "Withdrawing a signature on the forge needs a session: run `tt login` and then \
             `tt signature revoke {}` again.",
            args.target
        );
    }
    Ok(0)
}

/// `tt signature recheck`.
async fn recheck_signature(ctx: &Ctx, args: RecheckArgs) -> Result<i32> {
    let target = parse_target(ctx, &args.commit)?;
    let sha = crate::git::run(&[
        "rev-parse",
        "--verify",
        &format!("{}^{{object}}", args.commit),
    ])?
    .trim()
    .to_owned();
    // Publish the record first if it is still queued.
    let queue = Queue::new(ctx, &target.did);
    {
        let lock = queue.lock()?;
        if queue
            .read(&lock)?
            .iter()
            .any(|entry| entry.rkey == target.rkey)
        {
            let session = SigningSession::load(ctx, &target.did)?;
            let deadline = tokio::time::Instant::now() + queue::FLUSH_TIME;
            let drained = queue::drain(ctx, &queue, &lock, session, deadline).await?;
            if queue
                .read(&lock)?
                .iter()
                .any(|entry| entry.rkey == target.rkey)
            {
                bail!(
                    "the commit's record is still queued ({}); publish it first with `tt git \
                     flush`",
                    drained.reason.as_deref().unwrap_or("unknown reason")
                );
            }
            println!("Published the commit's signature record.");
        }
    }
    let config = Config::load(&ctx.dirs.config)?;
    let Some(origin) = forge::choose(ctx, args.forge.as_deref(), &config)? else {
        bail!("no forge configured: run `tt login --forge <url>`");
    };
    let forge = Forge::new(ctx, &origin)?;
    forge.require_credential()?;
    let repo = args.repo.trim_matches('/');
    let valid = !repo.is_empty()
        && repo.split('/').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
    if !valid {
        bail!("--repo is the repository's path on the forge, such as acme/platform/api");
    }
    let path = format!("/-/api/tree/{repo}/-/commits/{sha}/signature/recheck");
    match forge.send(Method::POST, &path, None).await {
        Ok(_) => {
            println!("{origin} is checking {sha} again.");
            Ok(0)
        }
        Err(error) if error.status == Some(reqwest::StatusCode::NOT_FOUND) => {
            eprintln!(
                "tt: this forge has no unverifiable result of yours for that commit ({sha} in \
                 {})",
                args.repo
            );
            Ok(1)
        }
        Err(error) if error.status == Some(reqwest::StatusCode::TOO_MANY_REQUESTS) => {
            eprintln!(
                "tt: too many re-checks; try again in {} seconds",
                error.retry_after.unwrap_or(60)
            );
            Ok(1)
        }
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_atproto::Mode;
    use tartan_atproto::signature::block::SignatureBlock;
    use tartan_atproto::signature::record::Salt;
    use tartan_atproto::signature::tid::Tid;

    #[test]
    fn extracts_sha1_and_sha256_commit_signatures() {
        let block = SignatureBlock {
            did: Did::parse("did:plc:abcdefghijklmnopqrstuvwx", Mode::Production).expect("did"),
            rkey: Tid::parse("3lbmxyz2abc2k").expect("tid"),
            cid: tartan_atproto::ipld::cid_for_dag_cbor(b"record"),
            salt: Salt::from_bytes([5; 32]),
        };
        let sig = block.write();
        let format_commit = |header: &str, tree: &str| {
            let mut commit = format!(
                "tree {tree}\nauthor A <a@b> 1 +0000\ncommitter C <c@d> 1 +0000\n{header} "
            );
            for (i, line) in sig.lines().enumerate() {
                if i > 0 {
                    commit.push(' ');
                }
                commit.push_str(line);
                commit.push('\n');
            }
            commit.push_str("\nmsg\n");
            commit.into_bytes()
        };

        let sha1_oid = "a".repeat(40);
        let sha1_raw = format_commit("gpgsig", &"1".repeat(40));
        let extracted1 =
            extract_object_signature("HEAD", "commit", &sha1_oid, &sha1_raw).expect("sha1");
        assert_eq!(
            classify(&extracted1, Mode::Production),
            SignatureClass::Tartan(block.clone())
        );

        let sha256_oid = "b".repeat(64);
        let sha256_raw = format_commit("gpgsig-sha256", &"2".repeat(64));
        let extracted256 =
            extract_object_signature("HEAD", "commit", &sha256_oid, &sha256_raw).expect("sha256");
        assert_eq!(
            classify(&extracted256, Mode::Production),
            SignatureClass::Tartan(block)
        );
    }

    #[test]
    fn revoke_url_percent_encodes_did_and_omits_empty_cid() {
        let path = signature_refresh_path("did:web:localhost%3A9400", "3lbmxyz2abc2k");
        assert_eq!(
            path,
            "/-/api/people/did%3Aweb%3Alocalhost%253A9400/signatures/3lbmxyz2abc2k/refresh"
        );
        assert_eq!(withdraw_body(true, false, None), None);
        assert_eq!(withdraw_body(true, false, Some("")), None);
        assert_eq!(withdraw_body(true, true, Some("bafyrei")), None);
        assert_eq!(withdraw_body(false, false, Some("bafyrei")), None);
        assert_eq!(
            withdraw_body(true, false, Some("bafyrei")),
            Some(json!({"withdraw": true, "cid": "bafyrei"}))
        );
    }
}
