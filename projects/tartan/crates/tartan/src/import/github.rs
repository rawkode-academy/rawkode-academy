//! What an import reads from GitHub's REST API: a repository, its labels, and its issues
//! with their comments. Pull requests, which the issues API also lists, are left out.

use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;

/// GitHub's REST API, unless `TARTAN_GITHUB_API_URL` names another (a GitHub Enterprise
/// server's `https://<host>/api/v3`, or a test's fake).
pub(crate) const DEFAULT_API: &str = "https://api.github.com";

/// The page size asked for; GitHub's largest.
const PER_PAGE: usize = 100;
/// The most pages read of one listing, so a runaway listing ends.
const MAX_PAGES: usize = 500;

/// A GitHub repository, as the import needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoMeta {
    /// `owner/name`, as GitHub spells it.
    pub full_name: String,
    /// The default branch; GitHub names one even for an empty repository.
    pub default_branch: String,
    /// The URL to clone over HTTPS.
    pub clone_url: String,
    /// The repository's page.
    pub html_url: String,
    /// Whether issues are switched on.
    pub has_issues: bool,
}

/// A failed GitHub call, worded for the person importing.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GitHubError {
    /// The repository is not there, or is private and no token (or a token without access)
    /// was given.
    #[error(
        "GitHub has no repository {0} that this import can see; for a private repository, give a token that can read it"
    )]
    NotFound(String),
    /// The token was refused.
    #[error("GitHub refused the token")]
    BadToken,
    /// GitHub's rate limit.
    #[error(
        "GitHub's rate limit was reached{0}; give a token, which GitHub allows far more requests"
    )]
    RateLimited(String),
    /// Anything else.
    #[error("GitHub: {0}")]
    Other(String),
}

/// A GitHub API client for one import.
pub(crate) struct GitHub {
    api: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl GitHub {
    /// The API at `api`, called with `token` when there is one.
    pub(crate) fn new(api: &str, token: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .user_agent("tartan-import")
            .build()
            .unwrap_or_default();
        Self {
            api: api.trim_end_matches('/').to_owned(),
            token: token.filter(|token| !token.trim().is_empty()),
            http,
        }
    }

    /// The `http.extraHeader` that lets Git clone over HTTPS with the token, if there is one.
    pub(crate) fn git_header(&self) -> Option<String> {
        self.token.as_ref().map(|token| {
            let basic =
                base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
            format!("Authorization: Basic {basic}")
        })
    }

    async fn get(&self, path: &str, what: &str) -> Result<Value, GitHubError> {
        let url = format!("{}{path}", self.api);
        let mut request = self
            .http
            .get(&url)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .await
            .map_err(|error| GitHubError::Other(error.without_url().to_string()))?;
        let status = response.status();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let (remaining, reset) = (header("x-ratelimit-remaining"), header("x-ratelimit-reset"));
        match status.as_u16() {
            200..=299 => response
                .json()
                .await
                .map_err(|error| GitHubError::Other(error.without_url().to_string())),
            401 => Err(GitHubError::BadToken),
            404 => Err(GitHubError::NotFound(what.to_owned())),
            403 | 429 if remaining.as_deref() == Some("0") || status.as_u16() == 429 => {
                let until = reset
                    .and_then(|reset| reset.parse::<u64>().ok())
                    .map(|reset| format!(" (it resets at Unix time {reset})"))
                    .unwrap_or_default();
                Err(GitHubError::RateLimited(until))
            }
            _ => {
                let body = response.text().await.unwrap_or_default();
                let message = serde_json::from_str::<Value>(&body)
                    .ok()
                    .and_then(|value| value["message"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| body.chars().take(200).collect());
                Err(GitHubError::Other(format!("{status}: {message}")))
            }
        }
    }

    /// Every item of a listing, page by page.
    async fn all(&self, path: &str, what: &str) -> Result<Vec<Value>, GitHubError> {
        let separator = if path.contains('?') { '&' } else { '?' };
        let mut items = Vec::new();
        for page in 1..=MAX_PAGES {
            let listed = self
                .get(
                    &format!("{path}{separator}per_page={PER_PAGE}&page={page}"),
                    what,
                )
                .await?;
            let listed = match listed {
                Value::Array(listed) => listed,
                _ => return Err(GitHubError::Other(format!("{what}: not a list"))),
            };
            let last = listed.len() < PER_PAGE;
            items.extend(listed);
            if last {
                break;
            }
        }
        Ok(items)
    }

    /// The repository `owner/name`.
    pub(crate) async fn repo(&self, repository: &str) -> Result<RepoMeta, GitHubError> {
        let value = self
            .get(&format!("/repos/{repository}"), repository)
            .await?;
        let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
        Ok(RepoMeta {
            full_name: text("full_name"),
            default_branch: text("default_branch"),
            clone_url: text("clone_url"),
            html_url: text("html_url"),
            has_issues: value["has_issues"].as_bool().unwrap_or(true),
        })
    }

    /// The names of the repository's labels, in GitHub's order.
    pub(crate) async fn labels(&self, repository: &str) -> Result<Vec<String>, GitHubError> {
        Ok(self
            .all(&format!("/repos/{repository}/labels"), repository)
            .await?
            .iter()
            .filter_map(|label| label["name"].as_str().map(str::to_owned))
            .collect())
    }

    /// Every issue, open and closed, oldest first; pull requests are left out.
    pub(crate) async fn issues(&self, repository: &str) -> Result<Vec<Value>, GitHubError> {
        let mut issues = self
            .all(
                &format!("/repos/{repository}/issues?state=all&sort=created&direction=asc"),
                repository,
            )
            .await?;
        issues.retain(|issue| issue.get("pull_request").is_none());
        Ok(issues)
    }

    /// An issue's comments, oldest first.
    pub(crate) async fn comments(
        &self,
        repository: &str,
        number: u64,
    ) -> Result<Vec<Value>, GitHubError> {
        self.all(
            &format!("/repos/{repository}/issues/{number}/comments"),
            repository,
        )
        .await
    }
}

/// Whether `repository` is `owner/name` as GitHub allows them.
pub(crate) fn valid_repository(repository: &str) -> bool {
    let Some((owner, name)) = repository.split_once('/') else {
        return false;
    };
    let owner_ok = !owner.is_empty()
        && owner.len() <= 39
        && owner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let name_ok = !name.is_empty()
        && name.len() <= 100
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    owner_ok && name_ok
}

/// `owner/name` from what a person pastes: `owner/name`, `github.com/owner/name` or a URL,
/// with or without `.git`.
pub(crate) fn repository_of(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let rest = rest
        .strip_prefix("www.github.com/")
        .or_else(|| rest.strip_prefix("github.com/"))
        .or_else(|| rest.strip_prefix("git@github.com:"))
        .unwrap_or(rest);
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    let repository = format!("{owner}/{name}");
    valid_repository(&repository).then_some(repository)
}

/// A GitHub timestamp (`2011-04-22T13:33:48Z`) in Unix milliseconds.
pub(crate) fn timestamp_ms(text: &str) -> Option<u64> {
    let (date, time) = text.trim_end_matches('Z').split_once('T')?;
    let mut date = date.split('-').map(str::parse::<i64>);
    let (year, month, day) = (date.next()?.ok()?, date.next()?.ok()?, date.next()?.ok()?);
    let time = time.split(['+', '.']).next()?;
    let mut time = time.split(':').map(str::parse::<i64>);
    let (hour, minute, second) = (time.next()?.ok()?, time.next()?.ok()?, time.next()?.ok()?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second;
    u64::try_from(seconds).ok().map(|s| s * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repositories_are_read_from_what_people_paste() {
        for input in [
            "rawkode/tartan",
            "https://github.com/rawkode/tartan",
            "https://github.com/rawkode/tartan.git",
            "github.com/rawkode/tartan/",
            "git@github.com:rawkode/tartan.git",
            "https://github.com/rawkode/tartan/issues",
        ] {
            assert_eq!(
                repository_of(input).as_deref(),
                Some("rawkode/tartan"),
                "{input}"
            );
        }
        assert_eq!(
            repository_of("a-b/c.d_e").as_deref(),
            Some("a-b/c.d_e"),
            "dots and underscores are allowed in names"
        );
        for bad in ["", "rawkode", "raw kode/x", "a/..", "https://github.com/"] {
            assert_eq!(repository_of(bad), None, "{bad}");
        }
    }

    #[test]
    fn timestamps() {
        assert_eq!(timestamp_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(
            timestamp_ms("2011-04-22T13:33:48Z"),
            Some(1_303_479_228_000)
        );
        assert_eq!(
            timestamp_ms("2024-02-29T23:59:59Z"),
            Some(1_709_251_199_000)
        );
        assert_eq!(timestamp_ms("not a time"), None);
    }

    #[test]
    fn the_token_reaches_git_as_basic_auth() {
        let github = GitHub::new(DEFAULT_API, Some("ghp_x".into()));
        let header = github.git_header().expect("a header");
        assert!(header.starts_with("Authorization: Basic "));
        assert!(
            GitHub::new(DEFAULT_API, Some("  ".into()))
                .git_header()
                .is_none()
        );
    }
}
