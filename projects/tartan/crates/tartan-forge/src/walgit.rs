//! [walgit](https://github.com/tobi/walgit) as the [`crate::GitHost`]: it stores repositories in the
//! object store, serves Git over smart HTTP and posts ref events to Tartan's webhook.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::git_objects::{
    Conflicts, GitCache, JjCommit, ObjectNotServed, SearchLimits, SearchResult, Walk,
};
use crate::{BrowseReply, GitBrowser, GitObjectReader, GitRepoAdmin, GitTreeReader};

/// Connect timeout for HTTP calls to walgit.
const WALGIT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Overall request timeout for HTTP calls to walgit.
const WALGIT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Maximum error response body bytes read for diagnostic messages.
const MAX_ERROR_BODY_BYTES: usize = 8 * 1024;
/// Maximum directory listing JSON response bytes (4 MiB).
const MAX_TREE_LISTING_BYTES: usize = 4 * 1024 * 1024;
/// Maximum raw file blob response bytes (16 MiB).
const MAX_BLOB_BYTES: usize = 16 * 1024 * 1024;
/// Maximum browsing API response bytes (16 MiB).
const MAX_BROWSE_BYTES: usize = 16 * 1024 * 1024;

/// A walgit server reached over HTTP.
#[derive(Clone, Debug)]
pub struct WalgitClient {
    base_url: String,
    token: Option<String>,
    http: reqwest::Client,
    cache: Option<Arc<GitCache>>,
}

impl WalgitClient {
    /// The server at `base_url`, called with the bearer `token` when there is one.
    pub fn new(base_url: &str, token: Option<String>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(WALGIT_CONNECT_TIMEOUT)
            .timeout(WALGIT_REQUEST_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            token,
            http,
            cache: None,
        }
    }

    /// Reads pushed objects through `cache` (design D8, *Reading objects*).
    pub fn with_cache(mut self, cache: GitCache) -> Self {
        self.cache = Some(Arc::new(cache));
        self
    }

    fn cache(&self) -> Result<Arc<GitCache>> {
        self.cache
            .clone()
            .ok_or_else(|| anyhow::anyhow!("this Git host client has no object cache"))
    }

    fn repo_api_base(&self, owner: &str, name: &str) -> Result<String> {
        let owner = encode_single_segment(owner, "owner")?;
        let name = encode_single_segment(name, "repo")?;
        Ok(format!("{}/{owner}/{name}/api", self.base_url))
    }

    async fn send_instrumented(
        &self,
        method: &'static str,
        operation: &'static str,
        request: reqwest::RequestBuilder,
    ) -> std::result::Result<reqwest::Response, reqwest::Error> {
        let mut trace_headers = reqwest::header::HeaderMap::new();
        tartan_telemetry::inject_http_context(&mut trace_headers);
        let started = Instant::now();
        let response = tracing::Instrument::instrument(
            request.headers(trace_headers).send(),
            tracing::info_span!(
                "walgit.http",
                http.request.method = method,
                walgit.operation = operation,
            ),
        )
        .await;
        let status = response.as_ref().ok().map(|r| r.status().as_u16());
        tartan_telemetry::metrics().record_http_client("walgit", method, status, started.elapsed());
        response
    }

    /// Whether walgit still serves `oid` in `owner/name`. A fetch of an object walgit no longer
    /// serves fails without a readable reason, so this asks walgit's API instead.
    #[tracing::instrument(skip(self), fields(owner, name, oid))]
    async fn serves(&self, owner: &str, name: &str, oid: &str) -> Result<bool> {
        // `GET /{owner}/{repo}/api/resolve/{sha}` resolves a commit or tag id, 404 otherwise.
        let base = self.repo_api_base(owner, name)?;
        let oid = encode_single_segment(oid, "oid")?;
        let url = format!("{base}/resolve/{oid}");
        let mut request = self.http.get(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = self
            .send_instrumented("GET", "serves", request)
            .await
            .with_context(|| format!("GET {url}"))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(false),
            status if status.is_success() => Ok(true),
            status => bail!("GET {url}: {status}"),
        }
    }
}

#[async_trait]
impl GitRepoAdmin for WalgitClient {
    #[tracing::instrument(skip(self), fields(owner, name))]
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()> {
        // walgit's `PUT /{owner}/{repo}/api` creates the repository (201) or finds it (200).
        let url = self.repo_api_base(owner, name)?;
        let mut request = self.http.put(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = self
            .send_instrumented("PUT", "create_repo", request)
            .await
            .with_context(|| format!("PUT {url}"))?;
        let status = response.status();
        if !status.is_success() {
            let body = read_error_snippet(response).await;
            bail!("PUT {url}: {status}: {body}");
        }
        Ok(())
    }

    #[tracing::instrument(skip(self), fields(owner, name))]
    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()> {
        // walgit's `DELETE /{owner}/{repo}/api` drops the manifest and every object under the
        // repository's prefix; it needs an admin token.
        let url = self.repo_api_base(owner, name)?;
        let mut request = self.http.delete(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = self
            .send_instrumented("DELETE", "delete_repo", request)
            .await
            .with_context(|| format!("DELETE {url}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status.is_success() {
            if let Some(cache) = self.cache.clone() {
                let key = format!("{owner}/{name}");
                let _ =
                    tartan_telemetry::spawn_blocking_instrumented(move || cache.remove_repo(&key))
                        .await;
            }
            return Ok(());
        }
        let body = read_error_snippet(response).await;
        bail!("DELETE {url}: {status}: {body}");
    }

    fn clone_url(&self, owner: &str, name: &str) -> String {
        let owner = percent_encode_segment(owner);
        let name = percent_encode_segment(name);
        format!("{}/{owner}/{name}.git", self.base_url)
    }

    fn forwarding_token(&self) -> Option<String> {
        self.token.clone()
    }

    fn local_objects(&self, owner: &str, name: &str) -> Option<std::path::PathBuf> {
        self.cache.as_ref()?.object_dir(&format!("{owner}/{name}"))
    }
}

#[async_trait]
impl GitTreeReader for WalgitClient {
    #[tracing::instrument(skip(self), fields(owner, name, rev, path))]
    async fn list_dir(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        // walgit's `GET /{owner}/{repo}/api/tree/{ref}/{path}` lists a directory.
        let base = self.repo_api_base(owner, name)?;
        let rev = encode_single_segment(rev, "rev")?;
        let encoded_path = encode_rel_path(path, true)?;
        let url = format!("{base}/tree/{rev}/{encoded_path}");
        let mut request = self.http.get(&url).header("accept", "application/json");
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = self
            .send_instrumented("GET", "list_dir", request)
            .await
            .with_context(|| format!("GET {url}"))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => {
                let bytes = read_body_capped(response, MAX_TREE_LISTING_BYTES, "tree listing")
                    .await
                    .with_context(|| format!("GET {url}"))?;
                let listing: serde_json::Value = serde_json::from_slice(&bytes)?;
                let entries = listing["entries"]
                    .as_array()
                    .map(|entries| {
                        entries
                            .iter()
                            .filter_map(|entry| {
                                Some(tartan_config::DirEntry {
                                    name: entry["name"].as_str()?.to_owned(),
                                    is_dir: entry["type"] == "tree",
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(Some(entries))
            }
            status => bail!("GET {url}: {status}"),
        }
    }

    #[tracing::instrument(skip(self), fields(owner, name, rev, path))]
    async fn read_file(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        // walgit's `GET /{owner}/{repo}/api/blob/{ref}/{path}?raw` answers the file's bytes.
        let base = self.repo_api_base(owner, name)?;
        let rev = encode_single_segment(rev, "rev")?;
        let encoded_path = encode_rel_path(path, false)?;
        let url = format!("{base}/blob/{rev}/{encoded_path}?raw");
        let mut request = self.http.get(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = self
            .send_instrumented("GET", "read_file", request)
            .await
            .with_context(|| format!("GET {url}"))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => {
                // Pre-upgrade hosts return JSON metadata for binary or large
                // blobs. Passing that to callers as file contents loses data.
                if response
                    .headers()
                    .get("content-type")
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.starts_with("application/json"))
                {
                    bail!("GET {url}: Git host returned metadata instead of file bytes");
                }
                let bytes = read_body_capped(response, MAX_BLOB_BYTES, "blob")
                    .await
                    .with_context(|| format!("GET {url}"))?;
                Ok(Some(bytes))
            }
            status => bail!("GET {url}: {status}"),
        }
    }

    async fn files(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        wanted: for<'p> fn(&'p str) -> bool,
        max_files: usize,
        _max_dirs: usize,
        max_bytes: usize,
    ) -> Result<std::collections::BTreeMap<String, String>> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, rev) = (self.token.clone(), rev.to_owned());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.files(
                &key,
                &url,
                token.as_deref(),
                &rev,
                wanted,
                max_files,
                max_bytes,
            )
        })
        .await?
    }
}

#[async_trait]
impl GitObjectReader for WalgitClient {
    async fn read_new_objects(
        &self,
        owner: &str,
        name: &str,
        new: &str,
        hidden: &[String],
        limit: usize,
        skip: &(dyn for<'s> Fn(&'s str) -> bool + Send + Sync),
    ) -> Result<Walk> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, new_owned, hidden) = (self.token.clone(), new.to_owned(), hidden.to_vec());
        // `skip` cannot cross into the blocking task, so the listing comes first and the bytes
        // of the listed objects `skip` keeps are read after it.
        let listed = tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.list_new_objects(&key, &url, token.as_deref(), &new_owned, &hidden, limit)
        })
        .await?;
        let mut walk = match listed {
            Ok(walk) => walk,
            Err(error) if error.downcast_ref::<ObjectNotServed>().is_some() => return Err(error),
            Err(error) => {
                if let Ok(false) = self.serves(owner, name, new).await {
                    return Err(ObjectNotServed {
                        oid: new.to_owned(),
                    }
                    .into());
                }
                return Err(error);
            }
        };
        let wanted: Vec<String> = walk
            .listed
            .iter()
            .map(|(oid, _)| oid.clone())
            .filter(|oid| !skip(oid))
            .collect();
        if !wanted.is_empty() {
            let cache = self.cache()?;
            let key = format!("{owner}/{name}");
            let url = self.clone_url(owner, name);
            let token = self.token.clone();
            walk.raw = tartan_telemetry::spawn_blocking_instrumented(move || {
                cache.read_objects_or_fetch(&key, &url, token.as_deref(), &wanted)
            })
            .await??;
        }
        Ok(walk)
    }

    async fn known_objects(&self, owner: &str, name: &str, oids: &[String]) -> Result<Vec<String>> {
        let Some((first, rest)) = oids.split_first() else {
            return Ok(Vec::new());
        };
        let cache = self.cache()?;
        let (key, rest) = (format!("{owner}/{name}"), rest.to_vec());
        let mut known = vec![first.clone()];
        known.extend(
            tartan_telemetry::spawn_blocking_instrumented(move || cache.held(&key, &rest))
                .await??,
        );
        Ok(known)
    }

    async fn read_objects(
        &self,
        owner: &str,
        name: &str,
        oids: &[String],
    ) -> Result<Option<Vec<crate::RawObject>>> {
        if oids.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let cache = self.cache()?;
        let key = format!("{owner}/{name}");
        let url = self.clone_url(owner, name);
        let token = self.token.clone();
        let wanted = oids.to_vec();
        let raw = tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.read_objects_or_fetch(&key, &url, token.as_deref(), &wanted)
        })
        .await??;
        Ok(Some(raw))
    }

    async fn is_ancestor(
        &self,
        owner: &str,
        name: &str,
        ancestor: &str,
        head: &str,
    ) -> Result<bool> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, ancestor, head) = (self.token.clone(), ancestor.to_owned(), head.to_owned());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.is_ancestor(&key, &url, token.as_deref(), &ancestor, &head)
        })
        .await?
    }

    async fn commits(
        &self,
        owner: &str,
        name: &str,
        range: &crate::CommitRange,
    ) -> Result<crate::CommitPage> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, range) = (self.token.clone(), range.clone());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.commits(&key, &url, token.as_deref(), &range)
        })
        .await?
    }

    async fn changed_paths(&self, owner: &str, name: &str, commit: &str) -> Result<Vec<String>> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, commit) = (self.token.clone(), commit.to_owned());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.changed_paths(&key, &url, token.as_deref(), &commit)
        })
        .await?
    }

    async fn compare(
        &self,
        owner: &str,
        name: &str,
        (base, head): (&str, &str),
        against: tartan_extensions::Against,
    ) -> Result<crate::ChangedPaths> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, base, head) = (self.token.clone(), base.to_owned(), head.to_owned());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.compare(&key, &url, token.as_deref(), (&base, &head), against)
        })
        .await?
    }
}

#[async_trait]
impl GitBrowser for WalgitClient {
    #[tracing::instrument(skip(self), fields(owner, name, rest))]
    async fn browse(
        &self,
        owner: &str,
        name: &str,
        rest: &str,
        query: Option<&str>,
        if_none_match: Option<&str>,
    ) -> Result<BrowseReply> {
        // walgit's read API (`web/API.md`): `/{owner}/{repo}/api/{rest}`. Only plain JSON is
        // asked for, so walgit never answers with its progress stream.
        let base = self.repo_api_base(owner, name)?;
        let encoded_rest = encode_browse_rest(rest)?;
        let mut url = format!("{base}/{encoded_rest}");
        if let Some(query) = query.filter(|q| !q.is_empty()) {
            if query.contains('#') || query.bytes().any(|b| b < 0x20 || b == 0x7f) {
                bail!("invalid query string in walgit browse request");
            }
            url.push('?');
            url.push_str(query);
        }
        let mut request = self.http.get(&url).header("accept", "application/json");
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        if let Some(tag) = if_none_match {
            request = request.header("if-none-match", tag);
        }
        let response = self
            .send_instrumented("GET", "browse", request)
            .await
            .map_err(|error| anyhow::anyhow!("GET {url}: {}", error.without_url()))?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let (content_type, cache_control, etag) = (
            header("content-type"),
            header("cache-control"),
            header("etag"),
        );
        let status = response.status().as_u16();
        let body = read_body_capped(response, MAX_BROWSE_BYTES, "browse")
            .await
            .with_context(|| format!("GET {url}"))?;
        Ok(BrowseReply {
            status,
            content_type,
            cache_control,
            etag,
            body,
        })
    }

    async fn jj_commits(
        &self,
        owner: &str,
        name: &str,
        commits: &[String],
    ) -> Result<HashMap<String, JjCommit>> {
        if commits.is_empty() {
            return Ok(HashMap::new());
        }
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, commits) = (self.token.clone(), commits.to_vec());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.jj_commits(&key, &url, token.as_deref(), &commits)
        })
        .await?
    }

    async fn conflicts(&self, owner: &str, name: &str, commit: &str) -> Result<Conflicts> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, commit) = (self.token.clone(), commit.to_owned());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.conflicts(&key, &url, token.as_deref(), &commit)
        })
        .await?
    }

    async fn search(
        &self,
        owner: &str,
        name: &str,
        commit: &str,
        query: &str,
    ) -> Result<SearchResult> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, commit, query) = (self.token.clone(), commit.to_owned(), query.to_owned());
        tartan_telemetry::spawn_blocking_instrumented(move || {
            cache.search(
                &key,
                &url,
                token.as_deref(),
                &commit,
                &query,
                &SearchLimits::default(),
            )
        })
        .await?
    }
}

/// Reads a `reqwest::Response` stream up to `max_bytes`, failing before buffering unbounded
/// payloads into memory.
async fn read_body_capped(
    mut response: reqwest::Response,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>> {
    if let Some(len) = response.content_length()
        && len > max_bytes as u64
    {
        bail!("walgit {label} response ({len} bytes) exceeded {max_bytes} byte limit");
    }
    let capacity = response
        .content_length()
        .and_then(|len| usize::try_from(len).ok())
        .map(|len| len.min(max_bytes))
        .unwrap_or(0);
    let mut buf = Vec::with_capacity(capacity);
    while let Some(chunk) = response.chunk().await? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            bail!("walgit {label} response exceeded {max_bytes} byte limit");
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

async fn read_error_snippet(mut response: reqwest::Response) -> String {
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = response.chunk().await {
        let remaining = MAX_ERROR_BODY_BYTES.saturating_sub(buf.len());
        if remaining == 0 {
            break;
        }
        let take = chunk.len().min(remaining);
        buf.extend_from_slice(&chunk[..take]);
        if buf.len() >= MAX_ERROR_BODY_BYTES {
            break;
        }
    }
    String::from_utf8_lossy(&buf).chars().take(300).collect()
}

fn is_unreserved(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
}

fn percent_encode_segment(segment: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if is_unreserved(byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn percent_encode_preserving_escapes(segment: &str) -> String {
    use std::fmt::Write as _;
    let bytes = segment.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(bytes[i + 1] as char);
            out.push(bytes[i + 2] as char);
            i += 3;
            continue;
        }
        if is_unreserved(bytes[i]) {
            out.push(bytes[i] as char);
        } else {
            let _ = write!(out, "%{:02X}", bytes[i]);
        }
        i += 1;
    }
    out
}

fn percent_decode_bytes(segment: &str) -> Vec<u8> {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn encode_single_segment(value: &str, label: &str) -> Result<String> {
    if value.is_empty() || matches!(value, "." | "..") || value.contains('\0') {
        bail!("invalid {label} segment {value:?}");
    }
    Ok(percent_encode_segment(value))
}

fn encode_rel_path(path: &str, allow_empty: bool) -> Result<String> {
    if path.is_empty() {
        if allow_empty {
            return Ok(String::new());
        }
        bail!("walgit path must not be empty");
    }
    let mut encoded = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || matches!(segment, "." | "..") || segment.contains('\0') {
            bail!("invalid path segment {segment:?} in {path:?}");
        }
        encoded.push(percent_encode_segment(segment));
    }
    Ok(encoded.join("/"))
}

fn encode_browse_rest(rest: &str) -> Result<String> {
    if rest.is_empty() {
        bail!("walgit browse path must not be empty");
    }
    let mut encoded = Vec::new();
    for segment in rest.split('/') {
        if segment.is_empty() {
            bail!("empty segment in walgit browse path {rest:?}");
        }
        let decoded = percent_decode_bytes(segment);
        if decoded == b"."
            || decoded == b".."
            || decoded.contains(&b'/')
            || decoded.contains(&b'\\')
            || decoded.contains(&0)
        {
            bail!("unsafe segment {segment:?} in walgit browse path");
        }
        encoded.push(percent_encode_preserving_escapes(segment));
    }
    Ok(encoded.join("/"))
}

/// One ref event as walgit's webhook sends it (walgit `docs/EVENTS.md`). Its dedup key is
/// `(repo, walgit.seq, ref_name)` and events of one repository arrive in `seq` order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefEvent {
    /// `create`, `update` or `delete`.
    pub action: String,
    /// `branch`, `tag` or empty.
    #[serde(default)]
    pub ref_type: String,
    /// The full ref name.
    pub ref_name: String,
    /// The old object id; all zeros on create.
    pub old: String,
    /// The new object id; all zeros on delete.
    pub new: String,
    /// The authenticated principal that pushed.
    #[serde(default)]
    pub pusher: String,
    /// Optional correlation id supplied by walgit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// `owner/name`.
    pub repo: String,
    /// walgit's log position of the change.
    #[serde(rename = "_walgit")]
    pub walgit: WalgitMeta,
}

/// Marks, after an account, a push by somebody whose work CI must not trust. The Git host keeps
/// the name a push is forwarded under in its log, so the mark arrives with the push, in order.
const UNTRUSTED_PUSHER: &str = ";untrusted";

/// The name to forward a push of `account` to the Git host under.
pub fn forwarded_pusher(account: &str, trusted: bool) -> String {
    if trusted {
        account.to_owned()
    } else {
        format!("{account}{UNTRUSTED_PUSHER}")
    }
}

/// The account of a [`RefEvent::pusher`], and whether CI may trust what it pushed.
pub fn read_pusher(pusher: &str) -> (&str, bool) {
    match pusher.strip_suffix(UNTRUSTED_PUSHER) {
        Some(account) => (account, false),
        None => (pusher, true),
    }
}

/// walgit's bookkeeping on a [`RefEvent`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalgitMeta {
    /// The repository's log sequence number, as a decimal string.
    pub seq: String,
    /// `push` or `ref_update`.
    #[serde(default)]
    pub entry_kind: String,
    /// Optional request id recorded by walgit for the push.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// Whether `signature`, an `X-Walgit-Signature` header of the form `sha256=<hex>`, is the
/// HMAC-SHA256 of `body` under `secret`. The comparison takes constant time.
pub fn verify_signature(secret: &[u8], body: &[u8], signature: &str) -> bool {
    let Some(hex_digest) = signature.strip_prefix("sha256=") else {
        return false;
    };
    let Ok(expected) = hex::decode(hex_digest) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&expected).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(secret: &[u8], body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("any key length");
        mac.update(body);
        format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
    }

    #[test]
    fn verifies_walgit_signatures() {
        let body = br#"[{"action":"create"}]"#;
        let signature = sign(b"secret", body);
        assert!(verify_signature(b"secret", body, &signature));
        assert!(!verify_signature(b"other", body, &signature));
        assert!(!verify_signature(b"secret", b"tampered", &signature));
        assert!(!verify_signature(b"secret", body, "md5=00"));
    }

    #[test]
    fn decodes_the_documented_event_shape() {
        let json = r#"{
            "action": "update", "ref_type": "branch", "ref_name": "refs/heads/main",
            "old": "48a0637", "new": "cb38da1", "pusher": "alice@example.com",
            "correlation_id": "d1f9", "repo": "acme/monorepo",
            "_walgit": {"schema_version": 1, "seq": "42", "entry_kind": "push", "request_id": "d1"}
        }"#;
        let event: RefEvent = serde_json::from_str(json).expect("decode");
        assert_eq!(event.walgit.seq, "42");
        assert_eq!(event.repo, "acme/monorepo");
        assert_eq!(event.correlation_id.as_deref(), Some("d1f9"));
        assert_eq!(event.walgit.request_id.as_deref(), Some("d1"));
    }

    #[test]
    fn percent_encodes_and_validates_url_segments() {
        assert_eq!(
            encode_single_segment("feature/a?b#c", "rev").expect("encode rev"),
            "feature%2Fa%3Fb%23c"
        );
        assert!(encode_single_segment("..", "rev").is_err());
        assert!(encode_single_segment("", "owner").is_err());

        assert_eq!(encode_rel_path("", true).expect("empty root"), "");
        assert!(encode_rel_path("", false).is_err());
        assert_eq!(
            encode_rel_path("dir/file name#1?.cue", false).expect("encode path"),
            "dir/file%20name%231%3F.cue"
        );
        assert!(encode_rel_path("a/../b", false).is_err());

        // Browse preserves existing percent escapes without double-encoding, while encoding raw
        // injection characters and rejecting traversal (literal or percent-encoded).
        assert_eq!(
            encode_browse_rest("blob/main/a%20b/c#d?x=1").expect("encode browse"),
            "blob/main/a%20b/c%23d%3Fx%3D1"
        );
        assert!(encode_browse_rest("tree/main/..").is_err());
        assert!(encode_browse_rest("tree/main/%2e%2e/secret").is_err());
        assert!(encode_browse_rest("tree/main/a%2fb").is_err());
    }

    #[tokio::test]
    async fn read_body_capped_rejects_oversized_responses() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut req = [0_u8; 512];
            let _ = socket.read(&mut req).await;
            let body = "x".repeat(256);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(resp.as_bytes()).await;
        });

        let client = reqwest::Client::new();
        let resp = client
            .get(format!("http://{addr}/big"))
            .send()
            .await
            .expect("send");
        let err = read_body_capped(resp, 64, "test")
            .await
            .expect_err("must reject oversized body");
        assert!(err.to_string().contains("64 byte limit"), "{err}");
        server.await.expect("server");
    }
}
