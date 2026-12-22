//! Reads a branch of another repository, whose server nobody vouched for.
//!
//! Git gets no credentials, talks HTTPS only to the public addresses the name resolved to, and
//! follows no redirect. It writes into a directory of its own that borrows the copy's objects,
//! so only what is new is transferred, and it runs with limits on time, memory and file size.

use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use reqwest::Url;
use tartan_forge::{BranchOutcome, RefusalCode};

use super::{Answer, refused};
use crate::import::git::{Limits, configure_protocol, git_bin, limited_command, reason};

/// Maximum time to look up the other server's name.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
/// Maximum time for one fetch from another repository.
const FETCH_TIMEOUT: Duration = Duration::from_secs(3 * 60);
/// What Git may use for one fetch. A pack is one file, so its size bounds the transfer.
const LIMITS: Limits = Limits {
    file_bytes: 256 * 1024 * 1024,
    memory_bytes: 3 * 1024 * 1024 * 1024,
};
/// Characters of the other server's complaint that a refusal repeats.
const REASON_CHARS: usize = 300;
/// Where the fetched branch is kept in the directory of its own.
const FETCHED: &str = "refs/heads/proposal";

/// Another repository, once its address was found fit to be reached.
#[derive(Debug)]
pub(super) struct Remote {
    url: Url,
    // `http.curloptResolve`, so that Git reaches the addresses that were checked.
    pin: Option<String>,
}

impl Remote {
    /// Checks `address` and looks its server up. `private` takes any address as it is, and
    /// reads this machine's own over plain HTTP.
    pub(super) async fn find(
        address: &str,
        private: bool,
    ) -> std::result::Result<Self, BranchOutcome> {
        let no = |why: &str| Err(refused(RefusalCode::Refused, format!("{address:?} {why}")));
        let Ok(mut url) = Url::parse(address) else {
            return no("is not a repository's address");
        };
        if private {
            // A test's own server has no certificate.
            if url.host_str() == Some("127.0.0.1") && url.set_scheme("http").is_err() {
                return no("is not a repository's address");
            }
            return Ok(Self { url, pin: None });
        }
        if url.scheme() != "https" || url.port().is_some() {
            return no("is not an https address on the usual port");
        }
        if !url.username().is_empty() || url.password().is_some() {
            return no("has credentials in it; only public repositories can be read");
        }
        url.set_query(None);
        url.set_fragment(None);
        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(&path);
        // The parser has already turned every spelling of an IP address into the usual one.
        let name = url.host_str().unwrap_or_default().to_owned();
        if let Ok(ip) = name.trim_matches(['[', ']']).parse::<IpAddr>() {
            if is_public(ip) {
                return Ok(Self { url, pin: None });
            }
            return no("is not a public address");
        }
        if name.is_empty() || name.ends_with('.') {
            return no("names no server");
        }
        let lookup =
            tokio::time::timeout(LOOKUP_TIMEOUT, tokio::net::lookup_host((&*name, 443))).await;
        let Ok(Ok(found)) = lookup else {
            return Err(refused(
                RefusalCode::Unreachable,
                format!("could not find the server {name}"),
            ));
        };
        let addresses: Vec<String> = found
            .map(|address| address.ip())
            .filter(|ip| is_public(*ip))
            .map(|ip| match ip {
                IpAddr::V4(ip) => ip.to_string(),
                IpAddr::V6(ip) => format!("[{ip}]"),
            })
            .collect();
        if addresses.is_empty() {
            return no("is not on a public address");
        }
        let pin = Some(format!("{name}:443:{}", addresses.join(",")));
        Ok(Self { url, pin })
    }

    /// The same repository at its address with `.git`, which some servers redirect to.
    fn dot_git(&self) -> Option<Self> {
        let path = self.url.path();
        if path.ends_with(".git") {
            return None;
        }
        let mut url = self.url.clone();
        url.set_path(&format!("{path}.git"));
        Some(Self {
            url,
            pin: self.pin.clone(),
        })
    }

    /// Fetches `branch`, a full ref, into the bare repository `into`, which holds or borrows
    /// `known`, and answers its commit.
    pub(super) async fn fetch(
        &self,
        branch: &str,
        into: &Path,
        known: &str,
    ) -> Result<std::result::Result<String, BranchOutcome>> {
        let mut answer = self.try_fetch(branch, into, known).await?;
        if let Err(BranchOutcome::Refused {
            code: RefusalCode::Unreachable,
            ..
        }) = &answer
            && let Some(other) = self.dot_git()
        {
            let second = other.try_fetch(branch, into, known).await?;
            // A repository that is not there under either address: the address as it was given
            // says it best.
            if !matches!(
                &second,
                Err(BranchOutcome::Refused {
                    code: RefusalCode::Unreachable,
                    ..
                })
            ) {
                answer = second;
            }
        }
        Ok(answer)
    }

    async fn try_fetch(
        &self,
        branch: &str,
        into: &Path,
        known: &str,
    ) -> Result<std::result::Result<String, BranchOutcome>> {
        let mut git = limited_command(&git_bin(), LIMITS);
        configure_protocol(&mut git, self.url.as_str(), false);
        if let Some(pin) = &self.pin {
            git.arg("-c").arg(format!("http.curloptResolve={pin}"));
        }
        for setting in [
            "http.lowSpeedLimit=1000",
            "http.lowSpeedTime=30",
            // Always one pack, whatever the number of objects, so that the limit holds.
            "fetch.unpackLimit=1",
            "fetch.fsckObjects=true",
            // Mapped packs count as memory.
            "core.packedGitWindowSize=32m",
            "core.packedGitLimit=256m",
            "pack.threads=2",
        ] {
            git.arg("-c").arg(setting);
        }
        git.args([
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-auto-maintenance",
            "--no-write-fetch-head",
        ])
        .arg(format!("--negotiation-tip={known}"))
        .arg("--")
        .arg(self.url.as_str())
        .arg(format!("+{branch}:{FETCHED}"))
        .env("GIT_DIR", into)
        // No .netrc or other files of the forge's own account.
        .env("HOME", into)
        .env("LC_ALL", "C");
        let Ok(output) = tokio::time::timeout(FETCH_TIMEOUT, git.output()).await else {
            return Ok(Err(refused(
                RefusalCode::Unreachable,
                format!("{} took too long to answer", self.url),
            )));
        };
        let output = output.context("run git to fetch from another repository")?;
        if !output.status.success() {
            return Ok(Err(self.complaint(branch, &output.stderr)));
        }
        let mut read = crate::import::git::command(&git_bin(), &[]);
        read.args(["rev-parse", "--verify", &format!("{FETCHED}^{{commit}}")])
            .env("GIT_DIR", into);
        let read = read.output().await.context("read the fetched commit")?;
        ensure!(
            read.status.success(),
            "could not read the fetched commit: {}",
            reason(&read.stderr)
        );
        let answer = Answer {
            code: read.status.code(),
            stdout: read.stdout,
            stderr: read.stderr,
        };
        Ok(Ok(answer.line()))
    }

    /// What Git's complaint about the other repository means.
    fn complaint(&self, branch: &str, stderr: &[u8]) -> BranchOutcome {
        let url = &self.url;
        let said = reason(stderr);
        let says = |words: &[&str]| words.iter().any(|word| said.contains(word));
        if says(&["couldn't find remote ref"]) {
            let branch = super::short(branch);
            return refused(
                RefusalCode::BranchMissing,
                format!("{url} has no branch {branch}"),
            );
        }
        // SIGXFSZ, from the limit on the size of a file.
        if says(&["signal 25", "File too large"]) {
            let most = LIMITS.file_bytes / (1024 * 1024);
            return refused(
                RefusalCode::TooLarge,
                format!("the branch brings more than {most} MiB of new data"),
            );
        }
        if says(&["mismatched algorithms", "hash algorithm"]) {
            return refused(
                RefusalCode::Refused,
                format!("{url} uses another hash than this repository"),
            );
        }
        if says(&[
            "could not read Username",
            "Authentication failed",
            "not found",
            "error: 401",
            "error: 403",
            "error: 404",
        ]) {
            return refused(
                RefusalCode::Unreachable,
                format!("{url} is private or does not exist"),
            );
        }
        let said: String = said
            .chars()
            .filter(|c| !c.is_control())
            .take(REASON_CHARS)
            .collect();
        if says(&["fsck error", "badObject", "invalid object"]) {
            return refused(
                RefusalCode::Refused,
                format!("the branch has objects that Git refuses: {said}"),
            );
        }
        refused(
            RefusalCode::Unreachable,
            format!("could not read {url}: {said}"),
        )
    }
}

fn is_public(ip: IpAddr) -> bool {
    tartan_atproto::fetch::is_public(ip)
}
