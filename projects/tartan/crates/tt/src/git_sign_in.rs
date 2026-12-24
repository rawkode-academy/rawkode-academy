//! Plain `git` with the sign-in of `tt login`. `tt` is Git's credential helper for the forges it
//! is signed in to: for each command it exchanges the CLI session for a token that lasts five
//! minutes and works for one repository, and hands it to Git without storing it anywhere.
//!
//! `tt login` writes three settings to the person's Git configuration, for that forge alone.
//! `tt allow-main` lets such pushes reach a protected `main` for ten minutes, once an owner
//! allows it in their browser.

use std::collections::BTreeMap;
use std::io::{IsTerminal as _, Read as _};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use reqwest::{Method, Url};
use serde_json::json;

use crate::account::{device_name, forge_sign_in, percent};
use crate::cli::AllowMainArgs;
use crate::config::Config;
use crate::ctx::Ctx;
use crate::forge::{self, ExchangeError, Forge, ForgeCredential};
use crate::git::{self, Scope};
use crate::loopback;
use crate::paths;
use crate::setup::program_path;
use crate::state::{self, now_ms};

/// The scope in the forge's challenge that lets a token push.
const WRITE: &str = "repo:write";
/// Git shows a user name in some messages; the forge ignores it.
const USERNAME: &str = "tt";
/// How often `tt allow-main` asks whether its request was answered.
const POLL: Duration = Duration::from_secs(1);

/// What Git tells its credential helper (`git help credential`, "INPUT/OUTPUT FORMAT").
#[derive(Debug, Default, PartialEq, Eq)]
struct Request {
    protocol: String,
    host: String,
    path: String,
    /// Whether this Git takes an `authtype` and a `credential` instead of a password (2.46).
    authtype: bool,
    /// Whether the forge's challenge asks for a token that pushes. `None` when Git passed no
    /// challenge (before 2.41).
    push: Option<bool>,
}

impl Request {
    fn parse(input: &str) -> Self {
        let mut request = Request::default();
        for (key, value) in input
            .lines()
            .take_while(|line| !line.is_empty())
            .filter_map(|line| line.split_once('='))
        {
            match key {
                "protocol" => request.protocol = value.to_owned(),
                "host" => request.host = value.to_owned(),
                "path" => request.path = value.to_owned(),
                "capability[]" => request.authtype |= value == "authtype",
                "wwwauth[]" => {
                    if let Some((_, scope)) = value.split_once("scope=\"") {
                        let scope = scope.split('"').next().unwrap_or_default();
                        request.push = Some(scope.split(' ').any(|scope| scope == WRITE));
                    }
                }
                _ => {}
            }
        }
        request
    }

    /// The clone URL of the repository on `origin`. Git LFS asks for paths below it.
    fn clone_url(&self, origin: &str) -> Option<String> {
        let path = self.path.trim_matches('/');
        let path = path
            .split_once(".git/")
            .map_or(path, |(repo, _)| repo)
            .trim_end_matches(".git");
        (!path.is_empty()).then(|| format!("{origin}/{path}.git"))
    }

    /// The answer that gives Git `secret`, which expires at `expires` (Unix seconds).
    fn answer(&self, secret: &str, expires: Option<i64>) -> String {
        let mut answer = if self.authtype {
            format!("capability[]=authtype\nauthtype=Bearer\ncredential={secret}\nephemeral=1\n")
        } else {
            format!("username={USERNAME}\npassword={secret}\n")
        };
        if let Some(expires) = expires {
            answer.push_str(&format!("password_expiry_utc={expires}\n"));
        }
        answer
    }
}

/// `tt git credential <operation>`, which Git runs. Only `get` does anything: nothing is stored,
/// so there is nothing to store or erase.
pub async fn credential(ctx: &Ctx, operation: &str) -> Result<i32> {
    if operation != "get" {
        return Ok(0);
    }
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .context("reading Git's request")?;
    match get(ctx, &Request::parse(&input)).await {
        Ok(answer) => print!("{answer}"),
        Err(error) => {
            // Without `quit`, Git would ask for a user name and a password, which nobody has.
            eprintln!("tt: {error:#}");
            println!("quit=1");
        }
    }
    Ok(0)
}

async fn get(ctx: &Ctx, request: &Request) -> Result<String> {
    let origin = ctx.forge_origin(&format!("{}://{}", request.protocol, request.host))?;
    let mut credential = forge::credential(ctx, &origin)?;
    let url = request.clone_url(&origin).ok_or_else(|| {
        anyhow!("Git did not say which repository it needs; run `tt login --forge {origin}` to set it up again")
    })?;
    let mut fresh = false;
    loop {
        let refused = match &credential {
            Some(held) if held.is_token() => return Ok(request.answer(&held.secret, None)),
            Some(held) => {
                let client = Forge::with_credential(&origin, Some(held.clone()))?;
                match client.git_token(&url, request.push.unwrap_or(true)).await {
                    Ok(token) => {
                        let expires = now_ms() / 1000 + token.expires_in;
                        return Ok(request.answer(&token.secret, Some(expires)));
                    }
                    Err(ExchangeError::Failed(error)) => return Err(error),
                    Err(ExchangeError::Ended) => Some(held.secret.clone()),
                }
            }
            None => None,
        };
        if fresh || !may_open_browser()? {
            bail!(
                "not signed in to {origin}, or the sign-in has ended; run `tt login --forge {origin}`"
            );
        }
        credential = Some(sign_in_again(ctx, &origin, refused.as_deref()).await?);
        fresh = true;
    }
}

/// Signs in through the browser, unless another `tt` did so while this one waited its turn:
/// Git can run several helpers at once.
async fn sign_in_again(ctx: &Ctx, origin: &str, refused: Option<&str>) -> Result<ForgeCredential> {
    let lock = paths::lock_file(&ctx.dirs.state.join("sign-in.lock"))?;
    let lock = tokio::task::spawn_blocking(move || lock.lock().map(|()| lock))
        .await
        .context("waiting for another sign-in")?
        .context("waiting for another sign-in")?;
    let mut held = forge::credential(ctx, origin)?;
    if held.as_ref().map(|held| held.secret.as_str()) == refused {
        let (me, _) = forge_sign_in(ctx, origin, None, false).await?;
        eprintln!("Signed in to {origin} as {}.", me.describe());
        held = forge::credential(ctx, origin)?;
    }
    drop(lock);
    held.ok_or_else(|| anyhow!("not signed in to {origin}"))
}

/// Whether somebody is there to sign in: a terminal, and a Git that may ask questions. Editors'
/// background fetches, scripts and agents get an error instead of a browser window.
fn may_open_browser() -> Result<bool> {
    if std::env::var("GIT_TERMINAL_PROMPT").is_ok_and(|value| value == "0") {
        return Ok(false);
    }
    let interactive = git::config_get("credential.interactive")?;
    if interactive.is_some_and(|value| ["false", "never", "0", "no"].contains(&value.as_str())) {
        return Ok(false);
    }
    Ok(std::io::stderr().is_terminal())
}

fn helper_key(origin: &str) -> String {
    format!("credential.{origin}.helper")
}

fn path_key(origin: &str) -> String {
    format!("credential.{origin}.useHttpPath")
}

/// The helper as Git runs it: a shell command, because of its leading `!`.
fn helper(program: &str) -> String {
    if program == "tt" {
        "!tt git credential".to_owned()
    } else {
        format!("!'{}' git credential", program.replace('\'', r"'\''"))
    }
}

fn is_ours(value: &str) -> bool {
    value.starts_with('!') && value.ends_with("tt git credential")
        || value.starts_with("!'") && value.ends_with("' git credential")
}

/// Makes `tt` Git's credential helper for `origin`. The first, empty helper drops the ones for
/// every site, such as a keychain that would keep the tokens; `useHttpPath` makes Git say which
/// repository it needs. When the configuration cannot be written, as with home-manager, says what
/// to add to it.
pub fn set_up(origin: &str) -> Result<()> {
    let value = helper(&program_path(None)?);
    let (key, path) = (helper_key(origin), path_key(origin));
    let wanted = [String::new(), value.clone()];
    if git::config_get_all(&key)?.ends_with(&wanted)
        && git::config_get(&path)?.as_deref() == Some("true")
    {
        println!("Git uses this sign-in for {origin}.");
        return Ok(());
    }
    let replaced: Vec<String> = Scope::Global
        .get_all(&key)
        .unwrap_or_default()
        .into_iter()
        .filter(|old| !old.is_empty() && !is_ours(old))
        .collect();
    let written = Scope::Global.unset(&key).and_then(|()| {
        Scope::Global.add(&key, "")?;
        Scope::Global.add(&key, &value)?;
        Scope::Global.set(&path, "true")
    });
    match written {
        Ok(()) => {
            println!(
                "Git now uses this sign-in for {origin}: clone, fetch and push need no token."
            );
            for old in replaced {
                println!("It replaces the credential helper {old:?} for {origin}.");
            }
        }
        Err(error) => {
            let quoted = value.replace('\\', r"\\").replace('"', "\\\"");
            println!(
                "Git's configuration could not be changed ({error:#}). To use this sign-in with \
                 Git, add this to it:\n\n[credential \"{origin}\"]\n\thelper =\n\thelper = \
                 \"{quoted}\"\n\tuseHttpPath = true\n"
            );
        }
    }
    Ok(())
}

/// Takes `tt` out of Git's configuration for `origin`, when it is there. A configuration that cannot
/// be written, as with home-manager, keeps it.
pub fn undo(origin: &str) -> Result<()> {
    let key = helper_key(origin);
    let Ok(helpers) = Scope::Global.get_all(&key) else {
        return Ok(());
    };
    if !helpers.iter().any(|value| is_ours(value)) {
        return Ok(());
    }
    Scope::Global.unset(&key)?;
    Scope::Global.unset(&path_key(origin))?;
    if Scope::Global.get_all(&key)?.is_empty() {
        println!("Git no longer uses tt for {origin}.");
    } else {
        println!(
            "Git's configuration could not be changed, so it still asks tt for {origin}, which \
             has no sign-in for it now."
        );
    }
    Ok(())
}

/// The forge and repository of a remote's URL, when it is one of `forges`.
fn of_remote(url: &str, forges: &BTreeMap<String, state::ForgeEntry>) -> Option<(String, String)> {
    let url = Url::parse(url.trim()).ok()?;
    let origin = url.origin().ascii_serialization();
    let path = url.path().trim_matches('/').trim_end_matches(".git");
    (forges.contains_key(&origin) && !path.is_empty()).then(|| (origin, path.to_owned()))
}

/// The forge and repository that this checkout's remotes name: `origin` first.
fn of_checkout(ctx: &Ctx) -> Result<Option<(String, String)>> {
    let forges = state::index(&ctx.dirs)?.forges;
    let names = git::output(&["remote"])?.unwrap_or_default();
    let mut names: Vec<&str> = names.lines().collect();
    names.sort_by_key(|name| *name != "origin");
    for name in names {
        let url = git::output(&["remote", "get-url", "--push", name])?;
        if let Some(found) = url.and_then(|url| of_remote(&url, &forges)) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// `tt allow-main`.
pub async fn allow_main(ctx: &Ctx, args: AllowMainArgs) -> Result<i32> {
    let checkout = match (&args.repo, &args.forge) {
        (Some(_), Some(_)) => None,
        _ => of_checkout(ctx)?,
    };
    let origin = match (&args.forge, &args.repo, &checkout) {
        (None, None, Some((origin, _))) => origin.clone(),
        (flag, _, _) => {
            let config = Config::load(&ctx.dirs.config)?;
            forge::choose(ctx, flag.as_deref(), &config)?
                .ok_or_else(|| anyhow!("no forge configured: pass `--forge <url>`"))?
        }
    };
    let repo = args
        .repo
        .or_else(|| {
            checkout
                .filter(|(remote, _)| *remote == origin)
                .map(|(_, repo)| repo)
        })
        .ok_or_else(|| {
            anyhow!(
                "this directory has no remote on a forge you are signed in to; name the \
                 repository: `tt allow-main acme/platform/api`"
            )
        })?;
    let client = Forge::new(ctx, &origin)?;
    if client.require_credential()?.is_token() {
        bail!(
            "signed in with an access token (`tt login --with-token`), whose own scopes decide; a session is needed: run `tt login`"
        );
    }
    let asked = client
        .send(
            Method::POST,
            "/-/auth/allow-main",
            Some(&json!({"repo": repo, "device": device_name()})),
        )
        .await?;
    let (Some(request), Some(url)) = (asked["request"].as_str(), asked["url"].as_str()) else {
        bail!("the forge's answer is not understood");
    };
    loopback::present(
        url,
        &format!("allow pushes to main of {repo}"),
        args.no_open,
    );
    let path = format!("/-/auth/allow-main?request={}", percent(request));
    let deadline = tokio::time::Instant::now() + loopback::WAIT;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(POLL).await;
        let answer = client.send(Method::GET, &path, None).await?;
        match answer["state"].as_str() {
            Some("pending") => {}
            Some("allowed") => {
                println!("Git on this machine may push to main of {repo} for ten minutes.");
                return Ok(0);
            }
            _ => bail!("not allowed; nothing changed"),
        }
    }
    bail!("nobody answered; nothing changed")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUSH: &str = "protocol=https\nhost=forge.example\npath=acme/api.git\n\
        capability[]=authtype\ncapability[]=state\nwwwauth[]=Basic realm=\"Tartan\"\n\
        wwwauth[]=Bearer realm=\"Tartan\", scope=\"repo:read repo:write\"\n\nignored=1\n";

    #[test]
    fn reads_what_git_asks_for() {
        let request = Request::parse(PUSH);
        assert_eq!(request.push, Some(true));
        assert!(request.authtype);
        let origin = "https://forge.example";
        let url = Some("https://forge.example/acme/api.git".to_owned());
        assert_eq!(request.clone_url(origin), url);

        let read = Request::parse("path=acme/api\nwwwauth[]=Bearer scope=\"repo:read\"\n");
        assert_eq!((read.push, read.authtype), (Some(false), false));
        assert_eq!(read.clone_url(origin), url);
        let lfs = Request::parse("path=acme/api.git/info/lfs\n");
        assert_eq!((lfs.push, lfs.clone_url(origin)), (None, url));
        assert_eq!(Request::parse("host=x\n").clone_url(origin), None);
    }

    #[test]
    fn answers_a_bearer_that_git_does_not_store_or_a_password() {
        assert_eq!(
            Request::parse(PUSH).answer("s", Some(9)),
            "capability[]=authtype\nauthtype=Bearer\ncredential=s\nephemeral=1\n\
             password_expiry_utc=9\n"
        );
        assert_eq!(
            Request::default().answer("s", None),
            "username=tt\npassword=s\n"
        );
    }

    #[test]
    fn quotes_the_program_and_knows_its_own_helper() {
        assert_eq!(helper("tt"), "!tt git credential");
        assert_eq!(helper("/a b/tt"), "!'/a b/tt' git credential");
        for program in ["tt", "/a b/tt", "/it's/tt"] {
            assert!(is_ours(&helper(program)));
        }
        assert!(!is_ours("!gh auth git-credential"));
        assert!(!is_ours("store"));
    }

    #[test]
    fn finds_the_repository_of_a_remote() {
        let forges = BTreeMap::from([(
            "https://forge.example".to_owned(),
            state::ForgeEntry::default(),
        )]);
        let found = Some(("https://forge.example".to_owned(), "acme/api".to_owned()));
        assert_eq!(
            of_remote("https://forge.example/acme/api.git\n", &forges),
            found
        );
        assert_eq!(
            of_remote("https://me@forge.example/acme/api", &forges),
            found
        );
        assert_eq!(of_remote("https://github.com/acme/api.git", &forges), None);
        assert_eq!(of_remote("git@forge.example:acme/api.git", &forges), None);
    }
}
