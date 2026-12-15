//! Website icons (S17): the opt-in, sealed in the keyring and off by
//! default, and the fetch.
//!
//! The host comes only from an item's URL bindings, through
//! [`dern_session::icons::icon_host`], which refuses private, local and IP
//! hosts. Only the one icon service is contacted, over the hardened client
//! (no proxy, no automatic redirect, a resolver that refuses local
//! addresses); [`IconFetch`] follows at most three redirects, only to the
//! service's own hosts, and keeps only a small image. Icons are cached in
//! memory only and dropped on every lock. Clients display the bytes and
//! never load an icon URL themselves.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use dern_core::vault::VaultRef;
use dern_session::icons::{
    IconFetch, IconHost, IconResponse, IconStep, MAX_ICON_BYTES, MAX_ICON_REDIRECTS, icon_host,
};
use dern_store::Keyring;
use url::Url;

use crate::{DernClient, DernError, Result, locked};

/// The most hosts whose icon (or whose lack of one) is cached.
const MAX_CACHED_ICONS: usize = 512;

/// A response to an icon request, as a transport read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconHttpResponse {
    /// The HTTP status code.
    pub status: u16,
    /// The `Location` header.
    pub location: Option<String>,
    /// The `Content-Type` header.
    pub content_type: Option<String>,
    /// The body, cut off after [`MAX_ICON_BYTES`] + 1 bytes.
    pub body: Vec<u8>,
}

/// Sends one icon request: a plain `GET` of `url` with no automatic
/// redirect. The client's own transport uses the hardened HTTP client;
/// tests install a mock.
#[async_trait]
pub trait IconTransport: Send + Sync {
    /// The response to a `GET` of `url`, its body read to at most
    /// [`MAX_ICON_BYTES`] + 1 bytes.
    async fn get(&self, url: &Url) -> std::result::Result<IconHttpResponse, String>;
}

/// The transport over [`dern_atproto::public_http_client`].
struct HardenedTransport {
    client: OnceLock<std::result::Result<reqwest::Client, String>>,
}

#[async_trait]
impl IconTransport for HardenedTransport {
    async fn get(&self, url: &Url) -> std::result::Result<IconHttpResponse, String> {
        let client = self
            .client
            .get_or_init(dern_atproto::public_http_client)
            .as_ref()
            .map_err(Clone::clone)?;
        let mut response = client
            .get(url.clone())
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let header = |name: reqwest::header::HeaderName| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let location = header(reqwest::header::LOCATION);
        let content_type = header(reqwest::header::CONTENT_TYPE);
        let status = response.status().as_u16();
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
            let room = (MAX_ICON_BYTES + 1).saturating_sub(body.len());
            body.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if body.len() > MAX_ICON_BYTES {
                break;
            }
        }
        Ok(IconHttpResponse {
            status,
            location,
            content_type,
            body,
        })
    }
}

/// Icons fetched while unlocked, by host. `None` remembers that a host has
/// no icon, so it is not asked again.
pub(crate) struct IconCache {
    transport: Option<Arc<dyn IconTransport>>,
    icons: HashMap<IconHost, Option<Vec<u8>>>,
}

impl IconCache {
    pub(crate) fn new() -> Self {
        Self {
            transport: None,
            icons: HashMap::new(),
        }
    }

    /// Drops every cached icon. Every lock runs it.
    pub(crate) fn clear(&mut self) {
        self.icons.clear();
    }

    fn transport(&mut self) -> Arc<dyn IconTransport> {
        Arc::clone(self.transport.get_or_insert_with(|| {
            Arc::new(HardenedTransport {
                client: OnceLock::new(),
            })
        }))
    }

    fn insert(&mut self, host: IconHost, icon: Option<Vec<u8>>) {
        if self.icons.len() >= MAX_CACHED_ICONS {
            self.icons.clear();
        }
        self.icons.insert(host, icon);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn set_transport(&mut self, transport: Arc<dyn IconTransport>) {
        self.transport = Some(transport);
        self.icons.clear();
    }
}

/// Fetches the icon for `host` through `transport`, or `None` when the
/// service has none or the fetch fails.
async fn fetch(transport: &dyn IconTransport, host: &IconHost) -> Option<Vec<u8>> {
    let mut fetch = IconFetch::new(host);
    // The first request and each redirect it may follow.
    for _ in 0..=MAX_ICON_REDIRECTS {
        let response = transport.get(fetch.url()).await.ok()?;
        match fetch.on_response(IconResponse {
            status: response.status,
            location: response.location.as_deref(),
            content_type: response.content_type.as_deref(),
            body: &response.body,
        }) {
            IconStep::Follow(_) => {}
            IconStep::Done(icon) => return Some(icon),
            IconStep::Refused(_) => return None,
        }
    }
    None
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Whether the user opted in to website icons. Off by default, and on
    /// a keyring written before the opt-in existed. Needs the app unlocked.
    pub async fn website_icons_enabled(&self) -> Result<bool> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(unlocked.contents.website_icons)
    }

    /// Turns website icons on or off and seals the choice in the keyring.
    /// Needs the app unlocked. With icons on, the host of an item's first
    /// public `https` URL binding is sent to the icon service, along with
    /// this device's address; turning them off drops every cached icon.
    pub async fn set_website_icons_enabled(&self, enabled: bool) -> Result<()> {
        let generation = self.lock_generation();
        if self.unlocked_guard().await.is_none() {
            return Err(locked());
        }
        let protection = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let path = self.keyring_path();
        let protector = protection.protector()?;
        tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector).update(|contents| {
                contents.website_icons = enabled;
                Ok(())
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring update task failed: {e}")))??;
        let mut guard = self.unlocked.lock().await;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let unlocked = guard.as_mut().ok_or_else(locked)?;
        unlocked.contents.website_icons = enabled;
        drop(guard);
        if !enabled {
            self.icon_cache().clear();
        }
        Ok(())
    }

    /// The website icon of the item `item` in `vault`, as image bytes (PNG,
    /// JPEG, GIF, WebP or ICO, at most 256 KiB), or `None`: when icons are
    /// off (nothing is fetched then), when the item has no public `https`
    /// URL binding, or when the service has no icon. Only the item's URL
    /// bindings are used, never its other fields, and the item's own host
    /// is never contacted.
    pub async fn website_icon(&self, vault: String, item: String) -> Result<Option<Vec<u8>>> {
        let generation = self.lock_generation();
        let engine = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(locked)?;
            if !unlocked.contents.website_icons {
                return Ok(None);
            }
            Arc::clone(&unlocked.engine)
        };
        let vault = VaultRef::parse(&vault)?;
        let resolved = engine.local_item(&vault, &item).await?;
        drop(engine);
        let Some(host) = icon_host(resolved.plaintext.urls.iter().map(|b| b.url.as_str())) else {
            return Ok(None);
        };
        let (cached, transport) = {
            let mut cache = self.icon_cache();
            (cache.icons.get(&host).cloned(), cache.transport())
        };
        if let Some(icon) = cached {
            return Ok(icon);
        }
        let icon = fetch(transport.as_ref(), &host).await;
        // Checked under the cache's mutex: a lock bumps the generation
        // before it clears the cache, so nothing fetched before a lock is
        // kept after it.
        let mut cache = self.icon_cache();
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        cache.insert(host, icon.clone());
        Ok(icon)
    }
}

impl DernClient {
    pub(crate) fn icon_cache(&self) -> std::sync::MutexGuard<'_, IconCache> {
        self.icons
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}
