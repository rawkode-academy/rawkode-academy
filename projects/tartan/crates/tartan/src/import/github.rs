//! What an import reads from GitHub's REST API: a repository, its labels, and its issues
//! with their comments. Pull requests, which the issues API also lists, are left out.

use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine as _;
use futures_util::{StreamExt, TryStreamExt, stream};
use serde_json::Value;
use tracing::Instrument as _;

use crate::gateway::HttpClientFactory;

/// GitHub's REST API, unless `TARTAN_GITHUB_API_URL` names another (a GitHub Enterprise
/// server's `https://<host>/api/v3`, or a test's fake).
pub(crate) const DEFAULT_API: &str = "https://api.github.com";

/// The page size asked for; GitHub's largest.
const PER_PAGE: usize = 100;
/// The most pages read of one listing, so a runaway listing ends.
const MAX_PAGES: usize = 2000;
/// Maximum JSON response body read from a single GitHub API request (8 MiB).
const MAX_API_BODY_BYTES: usize = 8 * 1024 * 1024;
/// Maximum error response body read from a failed GitHub API request (64 KiB).
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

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

/// One listing, following GitHub's cursor without retaining previous pages.
pub(crate) struct Pages<'a> {
    client: &'a GitHub,
    what: &'a str,
    next: Option<String>,
    remaining: usize,
}

impl Pages<'_> {
    async fn page(&mut self) -> Result<Option<Vec<Value>>, GitHubError> {
        let Some(url) = self.next.take() else {
            return Ok(None);
        };
        self.remaining = self.remaining.checked_sub(1).ok_or_else(|| {
            GitHubError::Other(format!("{} exceeded {MAX_PAGES} pages", self.what))
        })?;
        let (listed, next) = self.client.fetch(&url, self.what).await?;
        let Value::Array(listed) = listed else {
            return Err(GitHubError::Other(format!("{}: not a list", self.what)));
        };
        // Never forward the token to a different API.
        self.next = next.filter(|url| url.starts_with(&format!("{}/", self.client.api)));
        Ok(Some(listed))
    }

    /// Keep an empty page of pull requests distinct from the end of the listing.
    #[cfg(test)]
    pub(crate) async fn next_issues(&mut self) -> Result<Option<Vec<Value>>, GitHubError> {
        let Some(mut issues) = self.page().await? else {
            return Ok(None);
        };
        issues.retain(|issue| issue.get("pull_request").is_none());
        Ok(Some(issues))
    }
}

impl GitHub {
    /// The API at `api`, called with `token` when there is one.
    pub(crate) fn new(api: &str, token: Option<String>) -> Self {
        let http = HttpClientFactory::api("tartan-import", Duration::from_secs(60))
            .unwrap_or_else(|_| reqwest::Client::new());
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

    /// Only use the trusted GitHub host for code transfers. GitHub.com has a different API
    /// hostname. Enterprise installations supply their own API origin.
    pub(crate) fn remote(&self, meta: &RepoMeta) -> Result<super::git::Remote, GitHubError> {
        let invalid = || GitHubError::Other("Unexpected GitHub clone URL".into());
        let base = if self.api == DEFAULT_API {
            "https://github.com"
        } else {
            &self.api
        };
        let origin = reqwest::Url::parse(base).map_err(|_| invalid())?;
        let url = reqwest::Url::parse(&meta.clone_url).map_err(|_| invalid())?;
        if !valid_repository(&meta.full_name)
            || !matches!(origin.scheme(), "http" | "https")
            || url.origin() != origin.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.path() != format!("/{}.git", meta.full_name)
        {
            return Err(invalid());
        }
        Ok(super::git::Remote {
            url: url.to_string(),
            headers: self.git_header().into_iter().collect(),
        })
    }

    async fn get(&self, path: &str, what: &str) -> Result<Value, GitHubError> {
        Ok(self.fetch(&format!("{}{path}", self.api), what).await?.0)
    }

    /// The JSON at `url`, with the `next` page its `Link` header names.
    async fn fetch(&self, url: &str, what: &str) -> Result<(Value, Option<String>), GitHubError> {
        let started = Instant::now();
        let span = tracing::info_span!(
            "import.github.fetch",
            what,
            http.response.status_code = tracing::field::Empty,
            otel.status_code = tracing::field::Empty,
        );
        let span_inner = span.clone();
        async move {
            let mut request = self
                .http
                .get(url)
                .header("accept", "application/vnd.github+json")
                .header("x-github-api-version", "2022-11-28");
            let mut trace_headers = reqwest::header::HeaderMap::new();
            tartan_telemetry::inject_http_context(&mut trace_headers);
            request = request.headers(trace_headers);
            if let Some(token) = &self.token {
                request = request.bearer_auth(token);
            }
            let response = match request.send().await {
                Ok(response) => response,
                Err(error) => {
                    span_inner.record("otel.status_code", "ERROR");
                    tartan_telemetry::metrics().record_http_client(
                        "github",
                        "GET",
                        None,
                        started.elapsed(),
                    );
                    return Err(GitHubError::Other(error.without_url().to_string()));
                }
            };
            let status = response.status();
            span_inner.record("http.response.status_code", i64::from(status.as_u16()));
            if !status.is_success() {
                span_inner.record("otel.status_code", "ERROR");
            }
            tartan_telemetry::metrics().record_http_client(
                "github",
                "GET",
                Some(status.as_u16()),
                started.elapsed(),
            );
            let header = |name: &str| {
                response
                    .headers()
                    .get(name)
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_owned)
            };
            let (remaining, reset) = (header("x-ratelimit-remaining"), header("x-ratelimit-reset"));
            let next = header("link").and_then(|link| next_link(&link));
            match status.as_u16() {
                200..=299 => {
                    let bytes = HttpClientFactory::read_capped_bytes(response, MAX_API_BODY_BYTES)
                        .await
                        .map_err(GitHubError::Other)?;
                    serde_json::from_slice(&bytes)
                        .map(|value| (value, next))
                        .map_err(|error| GitHubError::Other(error.to_string()))
                }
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
                    let body = HttpClientFactory::read_capped_bytes(response, MAX_ERROR_BODY_BYTES)
                        .await
                        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                        .unwrap_or_default();
                    let message = serde_json::from_str::<Value>(&body)
                        .ok()
                        .and_then(|value| value["message"].as_str().map(str::to_owned))
                        .unwrap_or_else(|| body.chars().take(200).collect());
                    Err(GitHubError::Other(format!("{status}: {message}")))
                }
            }
        }
        .instrument(span)
        .await
    }

    fn pages<'a>(&'a self, path: &str, what: &'a str) -> Pages<'a> {
        let separator = if path.contains('?') { '&' } else { '?' };
        Pages {
            client: self,
            what,
            next: Some(format!("{}{path}{separator}per_page={PER_PAGE}", self.api)),
            remaining: MAX_PAGES,
        }
    }

    async fn all(&self, path: &str, what: &str) -> Result<Vec<Value>, GitHubError> {
        let mut pages = self.pages(path, what);
        let mut items = Vec::new();
        while let Some(page) = pages.page().await? {
            items.extend(page);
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

    /// All issues, open and closed, oldest first.
    #[cfg(test)]
    pub(crate) fn issues<'a>(&'a self, repository: &'a str) -> Pages<'a> {
        self.pages(
            &format!("/repos/{repository}/issues?state=all&sort=created&direction=asc"),
            repository,
        )
    }

    /// Fetch only requested issue numbers, in input order, without scanning the
    /// repository backlog. GitHub also serves pull requests on this endpoint.
    pub(crate) async fn selected_issues(
        &self,
        repository: &str,
        numbers: Vec<u32>,
    ) -> Result<Vec<Value>, GitHubError> {
        stream::iter(numbers)
            .map(|number| async move {
                let path = format!("/repos/{repository}/issues/{number}");
                let issue = self.get(&path, repository).await.map_err(|error| match error {
                    GitHubError::NotFound(_) => GitHubError::Other(format!(
                        "Cannot read {repository}#{number}. Check the number and token."
                    )),
                    other => other,
                })?;
                if issue.get("pull_request").is_some() {
                    return Err(GitHubError::Other(format!(
                        "{repository}#{number} is a pull request. Select issues only."
                    )));
                }
                // A transferred issue can redirect to another repository or number.
                if issue["number"] != number || issue["url"].as_str()
                    .is_some_and(|url| !url.eq_ignore_ascii_case(&format!("{}{path}", self.api)))
                {
                    return Err(GitHubError::Other(format!(
                        "{repository}#{number} no longer matches this issue. Check its current location."
                    )));
                }
                Ok(issue)
            })
            .buffered(4)
            .try_collect()
            .await
    }

    /// Read independent comment threads concurrently, keeping the input order and
    /// following each thread's cursor sequentially. Drop outstanding reads on error.
    pub(crate) async fn comments_for(
        &self,
        repository: &str,
        issues: &[Value],
    ) -> Result<Vec<Vec<Value>>, GitHubError> {
        let threads: Vec<_> = issues
            .iter()
            .map(|issue| {
                issue["number"]
                    .as_u64()
                    .filter(|_| issue["comments"].as_u64().unwrap_or(0) > 0)
            })
            .collect();
        stream::iter(threads)
            .map(|number| async move {
                let Some(number) = number else {
                    return Ok(Vec::new());
                };
                self.all(
                    &format!("/repos/{repository}/issues/{number}/comments"),
                    repository,
                )
                .await
            })
            .buffered(4)
            .try_collect()
            .await
    }
}

#[async_trait]
impl super::ImportProvider for GitHub {
    fn kind(&self) -> &'static str {
        "github"
    }

    async fn repo(&self, repository: &str) -> Result<RepoMeta, GitHubError> {
        GitHub::repo(self, repository).await
    }

    fn remote(&self, meta: &RepoMeta) -> Result<super::git::Remote, GitHubError> {
        GitHub::remote(self, meta)
    }

    async fn labels(&self, repository: &str) -> Result<Vec<String>, GitHubError> {
        GitHub::labels(self, repository).await
    }

    async fn selected_issues(
        &self,
        repository: &str,
        numbers: Vec<u32>,
    ) -> Result<Vec<Value>, GitHubError> {
        GitHub::selected_issues(self, repository, numbers).await
    }

    async fn issues_page(
        &self,
        repository: &str,
        cursor: Option<&str>,
    ) -> Result<(Vec<Value>, Option<String>), GitHubError> {
        let url = match cursor {
            Some(url) => url.to_owned(),
            None => format!(
                "{}/repos/{repository}/issues?state=all&sort=created&direction=asc&per_page={PER_PAGE}",
                self.api
            ),
        };
        let (listed, next) = self.fetch(&url, repository).await?;
        let Value::Array(mut listed) = listed else {
            return Err(GitHubError::Other(format!("{repository}: not a list")));
        };
        listed.retain(|issue| issue.get("pull_request").is_none());
        let next = next.filter(|url| url.starts_with(&format!("{}/", self.api)));
        Ok((listed, next))
    }

    async fn comments_for(
        &self,
        repository: &str,
        issues: &[Value],
    ) -> Result<Vec<Vec<Value>>, GitHubError> {
        GitHub::comments_for(self, repository, issues).await
    }
}

/// The `rel="next"` URL of a `Link` header, such as
/// `<https://api.github.com/…&after=Y3Vyc29y>; rel="next", <…>; rel="last"`.
fn next_link(link: &str) -> Option<String> {
    link.split(',').find_map(|part| {
        let (target, params) = part.split_once(';')?;
        let is_next = params
            .split(';')
            .any(|param| param.trim().replace(' ', "") == "rel=\"next\"");
        let target = target.trim().strip_prefix('<')?.strip_suffix('>')?;
        is_next.then(|| target.to_owned())
    })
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
    fn the_next_link_is_found() {
        let link = "<https://api.github.com/repositories/1/issues?per_page=100&after=Y3Vy>; \
                    rel=\"next\", <https://api.github.com/repositories/1/issues?page=1>; rel=\"first\"";
        assert_eq!(
            next_link(link).as_deref(),
            Some("https://api.github.com/repositories/1/issues?per_page=100&after=Y3Vy")
        );
        assert_eq!(next_link("<https://x/a>; rel=\"prev\""), None);
        assert_eq!(next_link(""), None);
    }

    /// A listing too large for page numbers: the fake refuses `page=` as GitHub does and pages
    /// by an `after` cursor in its `Link` header.
    #[tokio::test]
    async fn listings_follow_cursor_links() {
        use axum::extract::{Query, State};
        use axum::response::IntoResponse;
        use std::collections::HashMap;

        async fn issues(
            State(base): State<String>,
            Query(query): Query<HashMap<String, String>>,
        ) -> axum::response::Response {
            if query.contains_key("page") {
                return (
                    axum::http::StatusCode::UNPROCESSABLE_ENTITY,
                    axum::Json(serde_json::json!({"message": "use cursor based pagination"})),
                )
                    .into_response();
            }
            let start: u64 = query.get("after").and_then(|a| a.parse().ok()).unwrap_or(0);
            let end = (start + 100).min(250);
            let page: Vec<Value> = (start..end)
                .map(|n| {
                    if n < 100 {
                        serde_json::json!({"number": n + 1, "pull_request": {}})
                    } else {
                        serde_json::json!({"number": n + 1})
                    }
                })
                .collect();
            let mut response = axum::Json(page).into_response();
            if end < 250 {
                let next = format!(
                    "<{base}/repos/a/b/issues?state=all&per_page=100&after={end}>; rel=\"next\""
                );
                response
                    .headers_mut()
                    .insert("link", next.parse().expect("a header value"));
            }
            response
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let base = format!("http://{}", listener.local_addr().expect("address"));
        let app = axum::Router::new()
            .route("/repos/a/b/issues", axum::routing::get(issues))
            .with_state(base.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let github = GitHub::new(&base, None);
        let mut pages = github.issues("a/b");
        let mut listed = Vec::new();
        while let Some(page) = pages.next_issues().await.expect("page") {
            listed.extend(page);
        }
        assert_eq!(listed.len(), 150);
        assert_eq!(listed[0]["number"], 101);
        assert_eq!(listed[149]["number"], 250);
    }

    #[tokio::test]
    async fn concurrent_comments_keep_their_issue_and_skip_empty_threads() {
        use axum::extract::Path;
        use serde_json::json;
        use std::sync::Arc;
        use tokio::sync::Barrier;
        let gate = Arc::new(Barrier::new(2));
        let app = axum::Router::new().route(
            "/repos/a/b/issues/{number}/comments",
            axum::routing::get(move |Path(n): Path<u64>| {
                let gate = gate.clone();
                async move {
                    gate.wait().await;
                    axum::Json(json!([{"issue": n}]))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let github = GitHub::new(
            &format!("http://{}", listener.local_addr().expect("address")),
            None,
        );
        tokio::spawn(async move { axum::serve(listener, app).await });
        let issues = [
            json!({"number":5,"comments":1}),
            json!({"number":6,"comments":0}),
            json!({"number":7,"comments":1}),
        ];
        let comments =
            tokio::time::timeout(Duration::from_secs(5), github.comments_for("a/b", &issues))
                .await
                .expect("both requests in flight")
                .expect("comments");
        assert_eq!(
            comments,
            vec![vec![json!({"issue":5})], vec![], vec![json!({"issue":7})]]
        );
    }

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
    fn refresh_credentials_only_go_to_the_configured_repository() {
        let client = GitHub::new(DEFAULT_API, Some("sample".into()));
        let mut meta = RepoMeta {
            full_name: "acme/mono".into(),
            clone_url: "https://github.com/acme/mono.git".into(),
            default_branch: "main".into(),
            html_url: String::new(),
            has_issues: true,
        };
        assert_eq!(
            client
                .remote(&meta)
                .expect("canonical GitHub URL")
                .headers
                .len(),
            1
        );
        for url in [
            "file:///acme/mono.git",
            "https://github.com:1234/acme/mono.git",
            "https://github.com/acme/other.git",
            "https://github.com.example/acme/mono.git",
            "https://user@github.com/acme/mono.git",
            "https://github.com/acme/mono.git?token=bad",
        ] {
            meta.clone_url = url.into();
            assert!(client.remote(&meta).is_err(), "{url}");
        }
        let enterprise = GitHub::new("https://git.example/api/v3", None);
        meta.clone_url = "https://git.example/acme/mono.git".into();
        assert!(enterprise.remote(&meta).is_ok());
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
