//! SSRF-hardened HTTP feed fetcher and podcast audio downloader.

use std::path::Path;

use async_trait::async_trait;
use reqwest::StatusCode;
use reqwest::header::{ETAG, IF_MODIFIED_SINCE, IF_NONE_MATCH, LAST_MODIFIED};
use sough_core::ports::{FeedFetchResult, FeedFetcher};
use sough_core::{Error, Result};
use tokio::io::AsyncWriteExt as _;

use crate::endpoint::{
    MAX_AUDIO_DOWNLOAD_BYTES, MAX_FEED_BODY_BYTES, build_download_client, build_http_client,
    checked_feed_url, read_bounded_bytes,
};

const MAX_REDIRECTS: usize = 5;

/// Production [`FeedFetcher`] validating redirects and blocking SSRF targets.
pub struct HttpFeedFetcher {
    allow_insecure_local: bool,
    http: std::result::Result<reqwest::Client, String>,
    download_http: std::result::Result<reqwest::Client, String>,
}

impl Default for HttpFeedFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpFeedFetcher {
    /// Creates a hardened feed fetcher blocking private, loopback and metadata hosts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            allow_insecure_local: false,
            http: build_http_client(false),
            download_http: build_download_client(false),
        }
    }

    /// Permits loopback HTTP URLs for local devnet or integration tests.
    #[must_use]
    pub fn with_insecure_local(mut self, allow: bool) -> Self {
        self.allow_insecure_local = allow;
        self.http = build_http_client(allow);
        self.download_http = build_download_client(allow);
        self
    }

    async fn get_following_safe_redirects(
        &self,
        client: &reqwest::Client,
        initial_url: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<reqwest::Response> {
        let mut current = checked_feed_url(initial_url, self.allow_insecure_local)?;
        for hop in 0..=MAX_REDIRECTS {
            let mut req = client.get(current.clone());
            if hop == 0 {
                if let Some(tag) = etag {
                    req = req.header(IF_NONE_MATCH, tag);
                }
                if let Some(lm) = last_modified {
                    req = req.header(IF_MODIFIED_SINCE, lm);
                }
            }
            let res = req
                .send()
                .await
                .map_err(|e| Error::port("network", format!("fetch {current}: {e}")))?;

            if res.status().is_redirection() {
                if hop == MAX_REDIRECTS {
                    return Err(Error::Protocol(format!(
                        "too many redirects fetching {initial_url}"
                    )));
                }
                let loc = res
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| Error::Protocol("redirect missing Location header".into()))?;
                let next = current
                    .join(loc)
                    .map_err(|e| Error::malformed("redirect url", e))?;
                current = checked_feed_url(next.as_str(), self.allow_insecure_local)?;
                continue;
            }
            return Ok(res);
        }
        Err(Error::Protocol("redirect loop".into()))
    }
}

#[async_trait]
impl FeedFetcher for HttpFeedFetcher {
    async fn fetch(
        &self,
        url: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<FeedFetchResult> {
        let client = self
            .http
            .as_ref()
            .map_err(|e| Error::port("network", format!("http client: {e}")))?;
        let res = self
            .get_following_safe_redirects(client, url, etag, last_modified)
            .await?;

        if res.status() == StatusCode::NOT_MODIFIED {
            return Ok(FeedFetchResult::NotModified);
        }
        if !res.status().is_success() {
            return Err(Error::port(
                "network",
                format!("HTTP {} fetching {url}", res.status()),
            ));
        }
        let (status, headers, bytes) = read_bounded_bytes("feed", res, MAX_FEED_BODY_BYTES).await?;
        let _ = status;
        let next_etag = headers
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let next_lm = headers
            .get(LAST_MODIFIED)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Ok(FeedFetchResult::Updated {
            bytes,
            etag: next_etag,
            last_modified: next_lm,
        })
    }

    async fn download_to_file(&self, url: &str, dest_path: &Path) -> Result<(u64, String)> {
        let client = self
            .download_http
            .as_ref()
            .map_err(|e| Error::port("network", format!("http client: {e}")))?;
        let mut res = self
            .get_following_safe_redirects(client, url, None, None)
            .await?;
        if !res.status().is_success() {
            return Err(Error::port(
                "network",
                format!("HTTP {} downloading {url}", res.status()),
            ));
        }
        if let Some(len) = res.content_length()
            && len > MAX_AUDIO_DOWNLOAD_BYTES
        {
            return Err(Error::Protocol(format!(
                "audio file exceeds {MAX_AUDIO_DOWNLOAD_BYTES} byte limit"
            )));
        }
        let mime_type = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(';').next())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("audio/mpeg")
            .to_owned();

        if let Some(parent) = dest_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| Error::port("download", e))?;
        }
        let part_path = dest_path.with_extension("part");
        let mut file = tokio::fs::File::create(&part_path)
            .await
            .map_err(|e| Error::port("download", e))?;
        let mut total = 0u64;
        while let Some(chunk) = res
            .chunk()
            .await
            .map_err(|e| Error::port("network", format!("audio stream: {e}")))?
        {
            total = total.saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX));
            if total > MAX_AUDIO_DOWNLOAD_BYTES {
                drop(file);
                let _ = tokio::fs::remove_file(&part_path).await;
                return Err(Error::Protocol(format!(
                    "audio download exceeds {MAX_AUDIO_DOWNLOAD_BYTES} byte limit"
                )));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| Error::port("download", e))?;
        }
        file.flush().await.map_err(|e| Error::port("download", e))?;
        drop(file);
        tokio::fs::rename(&part_path, dest_path)
            .await
            .map_err(|e| Error::port("download", e))?;
        Ok((total, mime_type))
    }
}
