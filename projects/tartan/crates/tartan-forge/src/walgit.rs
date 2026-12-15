//! [walgit](https://github.com/tobi/walgit) as the [`GitHost`]: it stores repositories in the
//! object store, serves Git over smart HTTP and posts ref events to Tartan's webhook.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use std::collections::HashMap;
use std::sync::Arc;

use crate::git_objects::{
    Conflicts, GitCache, JjCommit, ObjectNotServed, SearchLimits, SearchResult, Walk,
};
use crate::{BrowseReply, GitHost};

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
        Self {
            base_url: base_url.trim_end_matches('/').to_owned(),
            token,
            http: reqwest::Client::new(),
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

    /// Whether walgit still serves `oid` in `owner/name`. A fetch of an object walgit no longer
    /// serves fails without a readable reason, so this asks walgit's API instead.
    async fn serves(&self, owner: &str, name: &str, oid: &str) -> Result<bool> {
        // `GET /{owner}/{repo}/api/resolve/{sha}` resolves a commit or tag id, 404 otherwise.
        let url = format!("{}/{owner}/{name}/api/resolve/{oid}", self.base_url);
        let mut request = self.http.get(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.with_context(|| format!("GET {url}"))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(false),
            status if status.is_success() => Ok(true),
            status => bail!("GET {url}: {status}"),
        }
    }
}

#[async_trait]
impl GitHost for WalgitClient {
    async fn create_repo(&self, owner: &str, name: &str) -> Result<()> {
        // walgit's `PUT /{owner}/{repo}/api` creates the repository (201) or finds it (200).
        let url = format!("{}/{owner}/{name}/api", self.base_url);
        let mut request = self.http.put(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.with_context(|| format!("PUT {url}"))?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            bail!(
                "PUT {url}: {status}: {}",
                body.chars().take(300).collect::<String>()
            );
        }
        Ok(())
    }

    async fn delete_repo(&self, owner: &str, name: &str) -> Result<()> {
        // walgit's `DELETE /{owner}/{repo}/api` drops the manifest and every object under the
        // repository's prefix; it needs an admin token.
        let url = format!("{}/{owner}/{name}/api", self.base_url);
        let mut request = self.http.delete(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request
            .send()
            .await
            .with_context(|| format!("DELETE {url}"))?;
        let status = response.status();
        if status == reqwest::StatusCode::NOT_FOUND || status.is_success() {
            return Ok(());
        }
        let body = response.text().await.unwrap_or_default();
        bail!(
            "DELETE {url}: {status}: {}",
            body.chars().take(300).collect::<String>()
        );
    }

    fn clone_url(&self, owner: &str, name: &str) -> String {
        format!("{}/{owner}/{name}.git", self.base_url)
    }

    fn forwarding_token(&self) -> Option<String> {
        self.token.clone()
    }

    fn local_objects(&self, owner: &str, name: &str) -> Option<std::path::PathBuf> {
        self.cache.as_ref()?.object_dir(&format!("{owner}/{name}"))
    }

    async fn list_dir(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<tartan_config::DirEntry>>> {
        // walgit's `GET /{owner}/{repo}/api/tree/{ref}/{path}` lists a directory.
        let url = format!("{}/{owner}/{name}/api/tree/{rev}/{path}", self.base_url);
        let mut request = self.http.get(&url).header("accept", "application/json");
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.with_context(|| format!("GET {url}"))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => {
                let listing: serde_json::Value = response.json().await?;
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

    async fn read_file(
        &self,
        owner: &str,
        name: &str,
        rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        // walgit's `GET /{owner}/{repo}/api/blob/{ref}/{path}?raw` answers the file's bytes.
        let url = format!("{}/{owner}/{name}/api/blob/{rev}/{path}?raw", self.base_url);
        let mut request = self.http.get(&url);
        if let Some(token) = &self.token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.with_context(|| format!("GET {url}"))?;
        match response.status() {
            reqwest::StatusCode::NOT_FOUND => Ok(None),
            status if status.is_success() => Ok(Some(response.bytes().await?.to_vec())),
            status => bail!("GET {url}: {status}"),
        }
    }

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
        let listed = tokio::task::spawn_blocking(move || {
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
            walk.raw =
                tokio::task::spawn_blocking(move || cache.read_objects(&key, &wanted)).await??;
        }
        Ok(walk)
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
        tokio::task::spawn_blocking(move || {
            cache.is_ancestor(&key, &url, token.as_deref(), &ancestor, &head)
        })
        .await?
    }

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
        let mut url = format!("{}/{owner}/{name}/api/{rest}", self.base_url);
        if let Some(query) = query.filter(|q| !q.is_empty()) {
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
        let response = request
            .send()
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
        let body = response.bytes().await?.to_vec();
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
        tokio::task::spawn_blocking(move || {
            cache.jj_commits(&key, &url, token.as_deref(), &commits)
        })
        .await?
    }

    async fn conflicts(&self, owner: &str, name: &str, commit: &str) -> Result<Conflicts> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, commit) = (self.token.clone(), commit.to_owned());
        tokio::task::spawn_blocking(move || cache.conflicts(&key, &url, token.as_deref(), &commit))
            .await?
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
        tokio::task::spawn_blocking(move || {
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

    async fn changed_paths(&self, owner: &str, name: &str, commit: &str) -> Result<Vec<String>> {
        let cache = self.cache()?;
        let (key, url) = (format!("{owner}/{name}"), self.clone_url(owner, name));
        let (token, commit) = (self.token.clone(), commit.to_owned());
        tokio::task::spawn_blocking(move || {
            cache.changed_paths(&key, &url, token.as_deref(), &commit)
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
        tokio::task::spawn_blocking(move || {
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
    /// `owner/name`.
    pub repo: String,
    /// walgit's log position of the change.
    #[serde(rename = "_walgit")]
    pub walgit: WalgitMeta,
}

/// walgit's bookkeeping on a [`RefEvent`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WalgitMeta {
    /// The repository's log sequence number, as a decimal string.
    pub seq: String,
    /// `push` or `ref_update`.
    #[serde(default)]
    pub entry_kind: String,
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
    }
}
