//! Pushing a repository's branches and tags to another Git host over SSH: a bare copy of the
//! repository, one `git push --porcelain` with a refspec per ref, and what the remote answered.
//!
//! Pushes are never atomic, so one refused branch does not hold the others back. SSH checks the
//! remote's host key against the lines the caller gives; a host without one is never pushed to.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Serialize;
use ssh_key::{LineEnding, PrivateKey};
use tartan_config::mirrors::known_hosts_name;
use tartan_forge::{git_host_forwarding_token, git_host_url};
use zeroize::Zeroizing;

use crate::import::git::{command, git_bin, reason, run};

/// The SSH host keys of GitHub, GitLab, Bitbucket and Codeberg, as they publish them:
/// <https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/githubs-ssh-key-fingerprints>,
/// <https://docs.gitlab.com/user/gitlab_com/#ssh-known_hosts-entries>,
/// <https://bitbucket.org/site/ssh> and <https://docs.codeberg.org/security/ssh-fingerprint/>.
pub const KNOWN_HOSTS: &[&str] = &[
    "github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
    "github.com ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=",
    "github.com ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQCj7ndNxQowgcQnjshcLrqPEiiphnt+VTTvDP6mHBL9j1aNUkY4Ue1gvwnGLVlOhGeYrnZaMgRK6+PKCUXaDbC7qtbW8gIkhL7aGCsOr/C56SJMy/BCZfxd1nWzAOxSDPgVsmerOBYfNqltV9/hWCqBywINIR+5dIg6JTJ72pcEpEjcYgXkE2YEFXV1JHnsKgbLWNlhScqb2UmyRkQyytRLtL+38TGxkxCflmO+5Z8CSSNY7GidjMIZ7Q4zMjA2n1nGrlTDkzwDCsw+wqFPGQA179cnfGWOWRVruj16z6XyvxvjJwbz0wQZ75XK5tKSb7FNyeIEs4TT4jk+S4dhPeAUC5y+bDYirYgM4GC7uEnztnZyaVWQ7B381AK4Qdrwt51ZqExKbQpTUNn+EjqoTwvqNj4kqx5QUCI0ThS/YkOxJCXmPUWZbhjpCg56i+2aB6CmK2JGhn57K5mj0MNdBXA4/WnwH6XoPWJzK5Nyu2zB3nAZp+S5hpQs+p1vN1/wsjk=",
    "gitlab.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAfuCHKVTjquxvt6CM6tdG4SLp1Btn/nOeHHE5UOzRdf",
    "gitlab.com ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBFSMqzJeV9rUzU4kWitGjeR4PWSa29SPqJ1fVkhtj3Hw9xjLVXVYrU9QlYWrOLXBpQ6KWjbjTDTdDkoohFzgbEY=",
    "bitbucket.org ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIazEu89wgQZ4bqs3d63QSMzYVa0MuJ2e2gKTKqu+UUO",
    "bitbucket.org ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBPIQmuzMBuKdWeF4+a2sjSSpBK0iqitSQ+5BM9KhpexuGt20JpTVM7u5BDZngncgrqDMbWdxMWWOGtZ9UgbqgZE=",
    "codeberg.org ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIVIC02vnjFyL+I4RHfvIGNtOgJMe769VTF1VR4EB3ZB",
];

/// Makes an Ed25519 key in OpenSSH's format, for a remote's admins to accept as a deploy key.
pub(crate) fn make_key(comment: &str) -> Result<Zeroizing<String>> {
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *seed).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    let mut made = PrivateKey::from(ssh_key::private::Ed25519Keypair::from_seed(&seed));
    made.set_comment(comment);
    Ok(made.to_openssh(LineEnding::LF)?)
}

/// The public half of `private`, as an `authorized_keys` line.
pub(crate) fn public_key(private: &str) -> Result<String> {
    Ok(PrivateKey::from_openssh(private)
        .context("the deploy key does not parse")?
        .public_key()
        .to_openssh()?)
}

/// The lines of `known` for the host of `url`; empty when none is known.
pub(crate) fn hosts_for<'a>(known: &'a [String], url: &str) -> Vec<&'a str> {
    let Some(host) = known_hosts_name(url) else {
        return Vec::new();
    };
    known
        .iter()
        .filter(|line| {
            line.split_whitespace()
                .next()
                .is_some_and(|hosts| hosts.split(',').any(|h| h == host))
        })
        .map(String::as_str)
        .collect()
}

/// The longest a fetch or a push may take.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Maximum refspecs passed to a single `git push` invocation to avoid `E2BIG`.
const PUSH_BATCH_REFS: usize = 200;

/// Maximum combined argument bytes for one `git push` batch.
const PUSH_BATCH_BYTES: usize = 64 * 1024;

/// Most of the mirror's `remote:` lines kept per run, and the longest each may be.
pub const REMOTE_LINES: usize = 40;

const REMOTE_LINE_CHARS: usize = 400;

/// Most refs pushed one at a time after a push the mirror declined as a whole.
const SINGLE_PUSHES: usize = 100;

/// A ref a mirror refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Rejected {
    /// The ref's full name.
    #[serde(rename = "ref")]
    pub name: String,
    /// What kind of refusal it was.
    pub code: RejectCode,
    /// When the mirror refused it, in milliseconds since the epoch.
    pub at_ms: u64,
    /// Git's reason, such as `non-fast-forward` or `stale info`.
    pub reason: String,
}

/// Why a mirror refused a ref.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectCode {
    /// The mirror has commits the repository lacks (`fetch first`).
    FetchFirst,
    /// The update is not a fast-forward of the mirror's commit.
    NonFastForward,
    /// The mirror does not hold the commit the push expected (`stale info`).
    StaleLease,
    /// The mirror's own rules declined it, such as a GitHub ruleset, a protected branch or a
    /// pre-receive hook.
    Declined,
    /// Any other refusal; the reason says what.
    Other,
}

impl RejectCode {
    /// The code as JSON names it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::FetchFirst => "fetch_first",
            Self::NonFastForward => "non_fast_forward",
            Self::StaleLease => "stale_lease",
            Self::Declined => "declined",
            Self::Other => "other",
        }
    }

    /// Classifies a `git push --porcelain` summary such as `[rejected] (fetch first)`.
    fn of(summary: &str) -> Self {
        if summary.contains("[remote rejected]") {
            return Self::Declined;
        }
        if summary.contains("fetch first") {
            Self::FetchFirst
        } else if summary.contains("non-fast-forward") {
            Self::NonFastForward
        } else if summary.contains("stale info") {
            Self::StaleLease
        } else {
            Self::Other
        }
    }
}

pub(crate) fn is_zero(sha: &str) -> bool {
    sha.bytes().all(|b| b == b'0')
}

pub(crate) fn mirrored(name: &str) -> bool {
    name.starts_with("refs/heads/") || name.starts_with("refs/tags/")
}

/// Whether `branches`, names or the start of some followed by `*`, include the ref `name`. Tags
/// are always included: which ones go along depends on their commits.
pub(crate) fn included(branches: &[String], name: &str) -> bool {
    let Some(branch) = name.strip_prefix("refs/heads/") else {
        return true;
    };
    branches.iter().any(|entry| match entry.strip_suffix('*') {
        Some(start) => branch.starts_with(start),
        None => branch == entry,
    })
}

/// What a forced push does with refs the repository lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Prune {
    /// They stay on the remote.
    Keep,
    /// They are deleted.
    Delete,
}

/// What to push to one mirror: `--force-with-lease` options and refspecs.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) options: Vec<String>,
    pub(crate) refspecs: Vec<String>,
}

impl Plan {
    /// Moves branches forward and adds branches and tags, overwriting nothing.
    pub(crate) fn plain(refs: &BTreeMap<String, String>) -> Self {
        Self {
            options: Vec::new(),
            refspecs: refs.keys().map(|name| format!("{name}:{name}")).collect(),
        }
    }

    /// Also rewrites refs, and deletes those `refs` lacks, while the remote still holds the
    /// commit `leases` names. A ref without a lease only moves forward.
    pub(crate) fn leased(
        refs: &BTreeMap<String, String>,
        leases: &BTreeMap<String, String>,
    ) -> Self {
        let mut plan = Self::plain(refs);
        for (name, sha) in leases.iter().filter(|(_, sha)| !is_zero(sha)) {
            plan.options
                .push(format!("--force-with-lease={name}:{sha}"));
            if !refs.contains_key(name) {
                plan.refspecs.push(format!(":{name}"));
            }
        }
        plan
    }

    /// Makes the remote's refs, `remote`, exactly `refs`, one refspec each so that a ref the
    /// remote declines can be told from the others.
    pub(crate) fn exact(refs: &BTreeMap<String, String>, remote: &BTreeSet<String>) -> Self {
        let kept = refs.keys().map(|name| format!("+{name}:{name}"));
        let deleted = remote.iter().filter(|name| !refs.contains_key(*name));
        Self {
            options: Vec::new(),
            refspecs: kept.chain(deleted.map(|name| format!(":{name}"))).collect(),
        }
    }

    /// Overwrites the remote's branches and tags, and with `prune` deletes the others.
    pub(crate) fn forced(prune: Prune) -> Self {
        Self {
            options: match prune {
                Prune::Keep => Vec::new(),
                Prune::Delete => vec!["--prune".into()],
            },
            refspecs: vec![
                "+refs/heads/*:refs/heads/*".into(),
                "+refs/tags/*:refs/tags/*".into(),
            ],
        }
    }

    /// The ref a one-refspec plan pushes to.
    fn target(&self) -> Option<String> {
        match self.refspecs.as_slice() {
            [only] => only.split_once(':').map(|(_, to)| to.to_owned()),
            _ => None,
        }
    }

    /// Whether one of the refspecs pushes to `name`.
    fn covers(&self, name: &str) -> bool {
        self.refspecs
            .iter()
            .any(|spec| spec.split_once(':').is_some_and(|(_, to)| to == name))
    }

    /// Splits a plan into bounded `git push` batches so large ref lists never hit `E2BIG`,
    /// preserving each ref's matching `--force-with-lease` option in its batch.
    fn batches(&self) -> Vec<Plan> {
        if self.refspecs.is_empty() {
            return Vec::new();
        }
        if self.options.iter().any(|opt| opt == "--prune")
            || (self.refspecs.len() <= PUSH_BATCH_REFS
                && self
                    .options
                    .iter()
                    .chain(&self.refspecs)
                    .map(|s| s.len() + 1)
                    .sum::<usize>()
                    <= PUSH_BATCH_BYTES)
        {
            return vec![Plan {
                options: self.options.clone(),
                refspecs: self.refspecs.clone(),
            }];
        }
        let mut lease_by_ref: HashMap<&str, &str> = HashMap::new();
        let mut global_options = Vec::new();
        for opt in &self.options {
            if let Some(rest) = opt.strip_prefix("--force-with-lease=")
                && let Some((ref_name, _)) = rest.rsplit_once(':')
            {
                lease_by_ref.insert(ref_name, opt.as_str());
            } else {
                global_options.push(opt.clone());
            }
        }
        let mut batches = Vec::new();
        let mut current = Plan {
            options: global_options.clone(),
            refspecs: Vec::new(),
        };
        let mut current_bytes: usize = global_options.iter().map(|s| s.len() + 1).sum();
        for refspec in &self.refspecs {
            let target_ref = refspec
                .split_once(':')
                .map_or(refspec.as_str(), |(_, to)| to);
            let lease_opt = lease_by_ref.get(target_ref).copied();
            let add_bytes = refspec.len() + 1 + lease_opt.map_or(0, |o| o.len() + 1);
            if !current.refspecs.is_empty()
                && (current.refspecs.len() >= PUSH_BATCH_REFS
                    || current_bytes + add_bytes > PUSH_BATCH_BYTES)
            {
                batches.push(current);
                current = Plan {
                    options: global_options.clone(),
                    refspecs: Vec::new(),
                };
                current_bytes = global_options.iter().map(|s| s.len() + 1).sum();
            }
            if let Some(opt) = lease_opt {
                current.options.push(opt.to_owned());
            }
            current.refspecs.push(refspec.clone());
            current_bytes += add_bytes;
        }
        if !current.refspecs.is_empty() {
            batches.push(current);
        }
        batches
    }
}

/// What a push did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Pushed {
    pub(crate) updated: usize,
    pub(crate) rejected: Vec<Rejected>,
    /// Refs the mirror now holds as the repository has them, changed or already up to date.
    pub(crate) confirmed: Vec<String>,
    /// Refs deleted on the mirror.
    pub(crate) deleted: Vec<String>,
    /// The mirror's `remote:` lines.
    pub(crate) remote: Vec<String>,
}

impl Pushed {
    /// The refs `plan` deletes that the mirror did not hold at their lease.
    fn stale_deletions(&self, plan: &Plan) -> Vec<String> {
        self.rejected
            .iter()
            .filter(|r| r.code == RejectCode::StaleLease)
            .filter(|r| {
                plan.refspecs
                    .iter()
                    .any(|spec| spec[..] == format!(":{}", r.name))
            })
            .map(|r| r.name.clone())
            .collect()
    }

    fn merge(&mut self, other: Pushed) {
        self.updated += other.updated;
        self.rejected.extend(other.rejected);
        self.confirmed.extend(other.confirmed);
        self.deleted.extend(other.deleted);
        for line in other.remote {
            if self.remote.len() < REMOTE_LINES && !self.remote.contains(&line) {
                self.remote.push(line);
            }
        }
    }
}

/// Reads `git push --porcelain`'s report: `<flag>\t<from>:<to>\t<summary>` per ref.
fn porcelain(stdout: &str) -> Pushed {
    let mut pushed = Pushed::default();
    for line in stdout.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(flag), Some(refs), summary) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let Some((_, to)) = refs.split_once(':') else {
            continue;
        };
        let summary = summary.unwrap_or_default().trim();
        match flag {
            " " | "+" | "*" => {
                pushed.updated += 1;
                pushed.confirmed.push(to.to_owned());
            }
            "=" => pushed.confirmed.push(to.to_owned()),
            "-" => {
                pushed.updated += 1;
                pushed.deleted.push(to.to_owned());
            }
            "!" => pushed.rejected.push(Rejected {
                name: to.to_owned(),
                code: RejectCode::of(summary),
                at_ms: 0,
                reason: summary
                    .trim_start_matches("[rejected]")
                    .trim_start_matches("[remote rejected]")
                    .trim()
                    .trim_start_matches('(')
                    .trim_end_matches(')')
                    .to_owned(),
            }),
            _ => {}
        }
    }
    pushed
}

/// What the mirror said during a push: Git's `remote:` lines, without colours or blank lines,
/// at most [`REMOTE_LINES`] of at most [`REMOTE_LINE_CHARS`] characters each.
fn remote_lines(stderr: &[u8]) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(stderr).lines() {
        let Some(rest) = line.trim_start().strip_prefix("remote:") else {
            continue;
        };
        let clean: String = strip_ansi(rest)
            .trim()
            .chars()
            .take(REMOTE_LINE_CHARS)
            .collect();
        if clean.is_empty() || clean.chars().all(|c| c == '-' || c == '—') {
            continue;
        }
        if lines.len() == REMOTE_LINES {
            break;
        }
        lines.push(clean);
    }
    lines
}

/// `text` without ANSI escape sequences or other control characters.
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if next.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if !c.is_control() || c == '\t' {
            out.push(c);
        }
    }
    out
}

/// The gateway's bare copy of one repository.
pub(crate) struct Copy {
    dir: PathBuf,
}

impl Copy {
    pub(crate) async fn open(parent: &std::path::Path, repo_id: &str) -> Result<Self> {
        let dir = parent.join(format!("{repo_id}.git"));
        if !dir.join("HEAD").exists() {
            tokio::fs::create_dir_all(&dir).await?;
            let mut init = command(&git_bin(), &[]);
            init.args(["init", "--quiet", "--bare"]).arg(&dir);
            run(init, "make a copy of the repository").await?;
        }
        Ok(Self { dir })
    }

    fn git(&self, headers: &[String]) -> tokio::process::Command {
        let mut git = command(&git_bin(), headers);
        git.env("GIT_DIR", &self.dir).env("LC_ALL", "C");
        git
    }

    /// A Git command that talks to a mirror over `ssh`, and only over SSH.
    fn git_ssh(&self, ssh: &Ssh) -> tokio::process::Command {
        let mut git = self.git(&[]);
        git.env("GIT_SSH_COMMAND", ssh.command())
            .env("GIT_SSH_VARIANT", "ssh")
            .env("GIT_ALLOW_PROTOCOL", "ssh");
        git
    }

    /// Makes the copy's branches and tags the Git host's.
    pub(crate) async fn fetch(&self, location: &str) -> Result<()> {
        let (owner, name) = location
            .split_once('/')
            .context("the repository has no Git host location")?;
        let url = git_host_url(owner, name)?;
        let headers: Vec<String> = git_host_forwarding_token()?
            .map(|token| format!("Authorization: Bearer {token}"))
            .into_iter()
            .collect();
        let mut fetch = self.git(&headers);
        if url.starts_with("http://") {
            fetch.env("GIT_ALLOW_PROTOCOL", "http");
        }
        fetch.args([
            "fetch",
            "--quiet",
            "--prune",
            "--no-tags",
            "--",
            &url,
            "+refs/heads/*:refs/heads/*",
            "+refs/tags/*:refs/tags/*",
        ]);
        tokio::time::timeout(TRANSFER_TIMEOUT, run(fetch, "fetch from the Git host"))
            .await
            .context("the fetch took too long")??;
        Ok(())
    }

    /// The copy's branches and tags, with their commits.
    pub(crate) async fn refs(&self) -> Result<BTreeMap<String, String>> {
        let mut list = self.git(&[]);
        list.args([
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads/",
            "refs/tags/",
        ]);
        Ok(run(list, "list the branches and tags")
            .await?
            .lines()
            .filter_map(|line| line.split_once(' '))
            .map(|(name, sha)| (name.to_owned(), sha.to_owned()))
            .collect())
    }

    /// Those of `refs`, the copy's, that `branches` include: the branches, and the tags of
    /// commits on them.
    pub(crate) async fn included(
        &self,
        refs: &BTreeMap<String, String>,
        branches: &[String],
    ) -> Result<BTreeMap<String, String>> {
        if branches.iter().any(|entry| entry == "*") {
            return Ok(refs.clone());
        }
        let mut kept: BTreeMap<String, String> = refs
            .iter()
            .filter(|(name, _)| name.starts_with("refs/heads/") && included(branches, name))
            .map(|(name, sha)| (name.clone(), sha.clone()))
            .collect();
        if kept.is_empty() {
            return Ok(kept);
        }
        let mut list = self.git(&[]);
        list.args(["for-each-ref", "--format=%(refname)"]);
        list.args(kept.values().map(|sha| format!("--merged={sha}")));
        list.arg("refs/tags/");
        for name in run(list, "list the branches' tags").await?.lines() {
            if let Some(sha) = refs.get(name) {
                kept.insert(name.to_owned(), sha.clone());
            }
        }
        Ok(kept)
    }

    /// The mirror's branches and tags.
    pub(crate) async fn remote_refs(&self, url: &str, ssh: &Ssh) -> Result<BTreeSet<String>> {
        let mut list = self.git_ssh(ssh);
        list.args([
            "ls-remote",
            "--refs",
            "--",
            url,
            "refs/heads/*",
            "refs/tags/*",
        ]);
        let listed = tokio::time::timeout(
            Duration::from_secs(120),
            run(list, "list the mirror's refs"),
        )
        .await
        .context("the mirror did not answer in time")??;
        Ok(listed
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(_, name)| name.to_owned())
            .filter(|name| mirrored(name))
            .collect())
    }

    async fn push(&self, url: &str, ssh: &Ssh, plan: &Plan) -> Result<Pushed> {
        let batches = plan.batches();
        if batches.is_empty() {
            return Ok(Pushed::default());
        }
        let mut total = Pushed::default();
        for batch in batches {
            let mut push = self.git_ssh(ssh);
            push.args(["push", "--porcelain", "--no-verify"])
                .args(&batch.options)
                .args(["--", url])
                .args(&batch.refspecs);
            let output = tokio::time::timeout(TRANSFER_TIMEOUT, push.output())
                .await
                .context("the push took too long")?
                .context("run git to push to the mirror")?;
            let mut pushed = porcelain(&String::from_utf8_lossy(&output.stdout));
            pushed.remote = remote_lines(&output.stderr);
            if !output.status.success() && pushed.rejected.is_empty() {
                anyhow::bail!(
                    "git could not push to the mirror: {}",
                    reason(&output.stderr)
                );
            }
            total.merge(pushed);
        }
        Ok(total)
    }
}

/// The SSH command a push runs: the mirror's key, its host keys only, never a prompt.
/// Overwrites the temporary key file before dropping so private key bytes are not left on disk.
pub(crate) struct Ssh {
    dir: tempfile::TempDir,
    key_len: usize,
    program: String,
    /// `-o` options that connect to a checked address instead of resolving the host again.
    address: String,
}

impl Ssh {
    pub(crate) fn new(program: &str, private: &str, known_hosts: &str) -> Result<Self> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let dir = tempfile::Builder::new()
            .prefix("tartan-mirror-ssh-")
            .tempdir()?;
        let mut key = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.path().join("key"))?;
        key.write_all(private.as_bytes())?;
        key.flush()?;
        std::fs::write(dir.path().join("known_hosts"), format!("{known_hosts}\n"))?;
        Ok(Self {
            dir,
            key_len: private.len(),
            program: program.to_owned(),
            address: String::new(),
        })
    }

    /// Connects to `address`, still checking the host key of `host` (as `known_hosts` names it).
    pub(crate) fn at(mut self, address: IpAddr, host: &str) -> Self {
        self.address = format!(" -o HostName={address} -o 'HostKeyAlias={host}'");
        self
    }

    /// `GIT_SSH_COMMAND`: Git runs it with the shell, so every path is quoted.
    fn command(&self) -> String {
        let quote = |path: &std::path::Path| {
            format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
        };
        format!(
            "{} -F /dev/null -i {} -o IdentitiesOnly=yes -o IdentityAgent=none -o UserKnownHostsFile={} -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes -o BatchMode=yes -o ConnectTimeout=30{}",
            quote(std::path::Path::new(&self.program)),
            quote(&self.dir.path().join("key")),
            quote(&self.dir.path().join("known_hosts")),
            self.address,
        )
    }
}

impl Drop for Ssh {
    fn drop(&mut self) {
        use std::io::Write as _;
        let key_path = self.dir.path().join("key");
        if let Ok(mut file) = std::fs::OpenOptions::new().write(true).open(&key_path) {
            let zeros = vec![0u8; self.key_len];
            let _ = file.write_all(&zeros);
            let _ = file.flush();
            let _ = file.set_len(0);
        }
        let _ = std::fs::remove_file(&key_path);
    }
}

/// Pushes `plan`, then pushes again without a lease every update refused only because the
/// mirror did not hold the leased commit. The mirror takes those only as fast-forwards, so a
/// mirror that was behind catches up and one with commits of its own is still reported.
/// Deletions are never retried without their lease, but one the mirror had made already is done.
///
/// A mirror can decline a whole push for one ref (GitHub's rules do), so when more than one
/// ref was declined, each is pushed again on its own, keeping its lease: the refs the mirror's
/// rules accept go through and only the one that breaks them stays declined.
pub(crate) async fn push_falling_back(
    copy: &Copy,
    url: &str,
    ssh: &Ssh,
    plan: &Plan,
) -> Result<Pushed> {
    let mut pushed = copy.push(url, ssh, plan).await?;
    let retry = stale_updates(plan, &pushed);
    if !retry.refspecs.is_empty() {
        pushed.rejected.retain(|r| !retry.covers(&r.name));
        let again = copy.push(url, ssh, &retry).await?;
        pushed.merge(again);
    }
    if !pushed.stale_deletions(plan).is_empty() {
        let remote = copy.remote_refs(url, ssh).await?;
        for name in pushed.stale_deletions(plan) {
            if !remote.contains(&name) {
                pushed.rejected.retain(|r| r.name != name);
                pushed.deleted.push(name);
            }
        }
    }
    let singles = declined_singly(plan, &pushed);
    if singles.is_empty() {
        return Ok(pushed);
    }
    for single in singles {
        let Some(name) = single.target() else {
            continue;
        };
        let again = copy.push(url, ssh, &single).await?;
        pushed.rejected.retain(|r| r.name != name);
        // A stale lease on its own still falls back to a fast-forward.
        let retry = stale_updates(&single, &again);
        let mut again = again;
        if !retry.refspecs.is_empty() {
            again.rejected.retain(|r| !retry.covers(&r.name));
            let last = copy.push(url, ssh, &retry).await?;
            again.merge(last);
        }
        pushed.merge(again);
    }
    Ok(pushed)
}

/// When the mirror declined more than one ref of `plan`, one plan per declined ref (with its
/// lease), at most [`SINGLE_PUSHES`].
fn declined_singly(plan: &Plan, pushed: &Pushed) -> Vec<Plan> {
    let declined: BTreeSet<&str> = pushed
        .rejected
        .iter()
        .filter(|r| r.code == RejectCode::Declined)
        .map(|r| r.name.as_str())
        .collect();
    if declined.len() < 2 || plan.options.iter().any(|opt| opt == "--prune") {
        return Vec::new();
    }
    plan.refspecs
        .iter()
        .filter_map(|spec| {
            let (_, to) = spec.split_once(':')?;
            if !declined.contains(to) {
                return None;
            }
            let lease = format!("--force-with-lease={to}:");
            Some(Plan {
                options: plan
                    .options
                    .iter()
                    .filter(|opt| opt.starts_with(&lease))
                    .cloned()
                    .collect(),
                refspecs: vec![spec.clone()],
            })
        })
        .take(SINGLE_PUSHES)
        .collect()
}

/// The updates in `plan` that `pushed` refused as stale, as a plan without leases.
fn stale_updates(plan: &Plan, pushed: &Pushed) -> Plan {
    let stale: BTreeSet<&str> = pushed
        .rejected
        .iter()
        .filter(|r| r.code == RejectCode::StaleLease)
        .map(|r| r.name.as_str())
        .collect();
    Plan {
        options: Vec::new(),
        refspecs: plan
            .refspecs
            .iter()
            .filter(|spec| {
                spec.split_once(':')
                    .is_some_and(|(from, to)| !from.is_empty() && stale.contains(to))
            })
            .cloned()
            .collect(),
    }
}

/// A failed push's reason, with what to do when the deploy key is missing.
pub(crate) fn explain(error: &anyhow::Error) -> String {
    let message = format!("{error:#}");
    if message.contains("Permission denied") || message.contains("publickey") {
        format!("{message}. Add the public key to the mirror as a deploy key with write access.")
    } else {
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn reads_the_porcelain_report() {
        let pushed = porcelain(concat!(
            "To https://github.com/acme/web.git\n",
            " \trefs/heads/main:refs/heads/main\t1111111..2222222\n",
            "=\trefs/heads/same:refs/heads/same\t[up to date]\n",
            "*\trefs/heads/new:refs/heads/new\t[new branch]\n",
            "-\t:refs/heads/gone\t[deleted]\n",
            "!\trefs/heads/dev:refs/heads/dev\t[rejected] (non-fast-forward)\n",
            "!\trefs/heads/x:refs/heads/x\t[rejected] (stale info)\n",
            "!\trefs/heads/y:refs/heads/y\t[rejected] (fetch first)\n",
            "!\trefs/heads/z:refs/heads/z\t[remote rejected] (push declined due to repository rule violations)\n",
            "Done\n",
        ));
        assert_eq!(pushed.updated, 3);
        assert_eq!(
            pushed.confirmed,
            ["refs/heads/main", "refs/heads/same", "refs/heads/new"]
        );
        assert_eq!(pushed.deleted, ["refs/heads/gone"]);
        assert_eq!(
            pushed.rejected,
            [
                Rejected {
                    name: "refs/heads/dev".into(),
                    code: RejectCode::NonFastForward,
                    at_ms: 0,
                    reason: "non-fast-forward".into()
                },
                Rejected {
                    name: "refs/heads/x".into(),
                    code: RejectCode::StaleLease,
                    at_ms: 0,
                    reason: "stale info".into()
                },
                Rejected {
                    name: "refs/heads/y".into(),
                    code: RejectCode::FetchFirst,
                    at_ms: 0,
                    reason: "fetch first".into()
                },
                Rejected {
                    name: "refs/heads/z".into(),
                    code: RejectCode::Declined,
                    at_ms: 0,
                    reason: "push declined due to repository rule violations".into()
                },
            ]
        );
    }

    #[test]
    fn keeps_what_the_mirror_said() {
        let stderr = concat!(
            "remote: error: GH013: Repository rule violations found for refs/heads/x.\n",
            "remote: \u{1b}[1;31m- Push cannot contain secrets\u{1b}[0m\n",
            "remote:\n",
            "remote: ------\n",
            "To github.com:acme/web.git\n",
            "error: failed to push some refs\n",
        );
        assert_eq!(
            remote_lines(stderr.as_bytes()),
            [
                "error: GH013: Repository rule violations found for refs/heads/x.",
                "- Push cannot contain secrets",
            ]
        );
        let many = "remote: line\n".repeat(REMOTE_LINES + 5);
        assert_eq!(remote_lines(many.as_bytes()).len(), REMOTE_LINES);
    }

    #[test]
    fn a_wholesale_decline_is_pushed_again_ref_by_ref_with_leases() {
        let refs = map(&[("refs/heads/main", B), ("refs/heads/bad", B)]);
        let leases = map(&[("refs/heads/main", A)]);
        let plan = Plan::leased(&refs, &leases);
        let pushed = porcelain(concat!(
            "!\trefs/heads/bad:refs/heads/bad\t[remote rejected] (push declined due to repository rule violations)\n",
            "!\trefs/heads/main:refs/heads/main\t[remote rejected] (push declined due to repository rule violations)\n",
        ));
        let singles = declined_singly(&plan, &pushed);
        assert_eq!(
            singles,
            [
                Plan {
                    options: Vec::new(),
                    refspecs: vec!["refs/heads/bad:refs/heads/bad".into()],
                },
                Plan {
                    options: vec![format!("--force-with-lease=refs/heads/main:{A}")],
                    refspecs: vec!["refs/heads/main:refs/heads/main".into()],
                },
            ]
        );
        assert_eq!(singles[1].target().as_deref(), Some("refs/heads/main"));
        // One declined ref is already alone.
        let one = porcelain(
            "!\trefs/heads/bad:refs/heads/bad\t[remote rejected] (push declined due to repository rule violations)\n",
        );
        assert!(declined_singly(&plan, &one).is_empty());
    }

    #[test]
    fn stale_updates_are_pushed_again_without_a_lease_but_deletions_are_not() {
        // Tartan's main was rebased onto the mirror's: the lease is Tartan's old commit, which
        // the mirror never had, so the fast-forward is refused as stale.
        let refs = map(&[("refs/heads/main", B), ("refs/heads/dev", B)]);
        let leases = map(&[
            ("refs/heads/main", A),
            ("refs/heads/dev", A),
            ("refs/heads/gone", A),
        ]);
        let plan = Plan::leased(&refs, &leases);
        let pushed = porcelain(concat!(
            "!\trefs/heads/main:refs/heads/main\t[rejected] (stale info)\n",
            "!\trefs/heads/dev:refs/heads/dev\t[rejected] (fetch first)\n",
            "!\t:refs/heads/gone\t[rejected] (stale info)\n",
        ));
        let retry = stale_updates(&plan, &pushed);
        assert!(retry.options.is_empty());
        assert_eq!(retry.refspecs, ["refs/heads/main:refs/heads/main"]);
        assert!(retry.covers("refs/heads/main"));
        assert!(!retry.covers("refs/heads/gone"));
        assert_eq!(pushed.stale_deletions(&plan), ["refs/heads/gone"]);
    }

    #[test]
    fn large_plans_batch_refspecs_with_matching_leases() {
        let mut refs = BTreeMap::new();
        let mut leases = BTreeMap::new();
        for i in 0..550 {
            let name = format!("refs/heads/branch-{i:04}");
            refs.insert(name.clone(), B.to_owned());
            if i % 2 == 0 {
                leases.insert(name, A.to_owned());
            }
        }
        let plan = Plan::leased(&refs, &leases);
        let batches = plan.batches();
        assert!(
            batches.len() >= 3,
            "expected >=3 batches, got {}",
            batches.len()
        );
        let mut seen_refs = BTreeSet::new();
        for batch in &batches {
            assert!(batch.refspecs.len() <= PUSH_BATCH_REFS);
            let total_bytes: usize = batch
                .options
                .iter()
                .chain(&batch.refspecs)
                .map(|s| s.len() + 1)
                .sum();
            assert!(total_bytes <= PUSH_BATCH_BYTES);
            for refspec in &batch.refspecs {
                let target = refspec.split_once(':').expect("colon").1;
                seen_refs.insert(target.to_owned());
                let expected_opt = format!("--force-with-lease={target}:{A}");
                assert_eq!(
                    batch.options.contains(&expected_opt),
                    leases.contains_key(target)
                );
            }
        }
        assert_eq!(seen_refs.len(), 550);
    }

    #[test]
    fn plain_plans_neither_overwrite_nor_delete() {
        let plan = Plan::plain(&map(&[("refs/heads/main", B), ("refs/tags/v1", A)]));
        assert!(plan.options.is_empty());
        assert_eq!(
            plan.refspecs,
            [
                "refs/heads/main:refs/heads/main",
                "refs/tags/v1:refs/tags/v1"
            ]
        );
    }

    #[test]
    fn branches_are_named_or_share_a_start() {
        let named = ["main".to_owned(), "release/*".to_owned()];
        for (name, expected) in [
            ("refs/heads/main", true),
            ("refs/heads/release/1", true),
            ("refs/heads/release/1/hotfix", true),
            ("refs/heads/main-2", false),
            ("refs/heads/feature", false),
            ("refs/tags/v1", true),
        ] {
            assert_eq!(included(&named, name), expected, "{name}");
        }
        assert!(included(&["*".to_owned()], "refs/heads/feature"));
    }

    #[test]
    fn exact_plans_overwrite_and_delete_the_rest() {
        let remote = ["refs/heads/main", "refs/heads/extra"].map(str::to_owned);
        let plan = Plan::exact(&map(&[("refs/heads/main", B)]), &remote.into());
        assert!(plan.options.is_empty());
        assert_eq!(
            plan.refspecs,
            ["+refs/heads/main:refs/heads/main", ":refs/heads/extra"]
        );
    }

    #[test]
    fn a_checked_address_keeps_the_hosts_key() {
        let ssh = Ssh::new("ssh", "key", "line").expect("files");
        assert!(!ssh.command().contains("HostName"));
        let ssh = ssh.at(IpAddr::from([140, 82, 121, 4]), "[git.example.com]:2222");
        assert!(
            ssh.command()
                .ends_with("-o HostName=140.82.121.4 -o 'HostKeyAlias=[git.example.com]:2222'"),
            "{}",
            ssh.command()
        );
    }

    #[test]
    fn built_in_host_keys_parse() {
        // The crate reads only the algorithm Tartan makes keys with.
        for line in KNOWN_HOSTS.iter().filter(|l| l.contains(" ssh-ed25519 ")) {
            let (_, key) = line.split_once(' ').expect("a host and a key");
            ssh_key::PublicKey::from_openssh(key).unwrap_or_else(|e| panic!("{line}: {e}"));
        }
    }
}
