//! Webhook subscriptions on the OAuth-authenticated Streamable HTTP endpoint.

mod callback;
mod events;
mod worker;

use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tartan_config::access::BUILDS_READ;
use tartan_forge::{
    InstallationQuery, NodeInfo, ReadWebhookEvents, WebhookPage, ci_ledger_handle,
    extension_handle, identity_handle, mcp_webhooks as store, repo_handle,
};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use super::{RpcError, encode_cursor, format_iso8601_ms, parse_cursor};
use crate::auth::sha256_hex;
use crate::mcp_oauth::{self, McpSession};
use crate::{Access, ApiError, GatewayState, Principal, pull_routes, secrets::Sealer};
use callback::{Keys, Transport};
use events::{Feed, Filter};

pub use worker::spawn_mcp_webhooks;

const DAY_MS: i64 = 24 * 60 * 60_000;
const VERIFIED_MS: i64 = 10 * 60_000;

pub(crate) struct Webhooks {
    sealer: Sealer,
    transport: Arc<dyn Transport>,
    challenges: Semaphore,
}

impl Access {
    /// Enable webhook delivery after enabling MCP. All gateways on a forge must share this
    /// dedicated 32-byte base64 key. There is deliberately no plaintext storage mode.
    pub fn enable_mcp_webhooks(&mut self, key: &str) -> anyhow::Result<()> {
        let server = self
            .mcp
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("enable MCP first"))?;
        server.webhooks = Some(Webhooks {
            sealer: Sealer::new(key, "TARTAN_MCP_EVENTS_KEY")?,
            transport: Arc::new(callback::Https),
            challenges: Semaphore::new(8),
        });
        Ok(())
    }
}

/// The only representation of these fields outside the gateway is authenticated ciphertext.
#[derive(Serialize, Deserialize)]
struct Target {
    filter: Filter,
    repo_id: String,
    write: bool,
    url: String,
    keys: Keys,
}

impl Webhooks {
    fn seal(&self, id: &str, target: &Target) -> anyhow::Result<String> {
        let bytes = Zeroizing::new(serde_json::to_vec(target)?);
        Ok(STANDARD.encode(self.sealer.seal(id, &bytes)?))
    }

    fn open(&self, id: &str, sealed: &str) -> anyhow::Result<Target> {
        let bytes = self.sealer.open(id, &STANDARD.decode(sealed)?)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Params {
    name: String,
    arguments: Map<String, Value>,
    delivery: Destination,
    cursor: Option<String>,
    ttl_ms: Option<i64>,
    #[serde(rename = "_meta")]
    _meta: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Destination {
    mode: String,
    url: String,
    secret: Option<String>,
}

fn unavailable(_: anyhow::Error) -> RpcError {
    RpcError::new(-32603, "Tartan unavailable")
}

fn lookup_error(error: ApiError) -> RpcError {
    match error {
        ApiError::Unauthorized | ApiError::Forbidden(_) => RpcError::new(-32024, "Forbidden"),
        ApiError::NotFound(_) => {
            RpcError::new(-32023, "Repository, project or extension not found")
        }
        _ => RpcError::new(-32603, "Tartan unavailable"),
    }
}

/// A resolved and authorized feed. Clients never choose an actor address.
struct Source {
    repo: NodeInfo,
    feed: Feed,
    id: String,
}

impl Source {
    async fn resolve(
        state: &GatewayState,
        principal: &Principal,
        repo: NodeInfo,
        filter: &Filter,
    ) -> Result<Self, ApiError> {
        let caller = crate::repo_rights::known_repo(state, principal, &repo).await?;
        if !caller.rights.read || repo.path != filter.repository {
            return Err(ApiError::Forbidden("repository read required".into()));
        }
        let feed = filter
            .feed()
            .ok_or_else(|| ApiError::NotFound("Event type".into()))?;
        let id = match feed {
            Feed::Repository => format!("repo:{}", repo.id),
            Feed::Pulls => {
                let installation = repo_handle(&state.client, &repo.id, repo.pool.clone())?
                    .send(InstallationQuery {
                        project: String::new(),
                        extension_id: pull_routes::EXTENSION.to_owned(),
                    })
                    .await?
                    .ok_or_else(|| ApiError::NotFound("Pull requests".into()))?;
                format!("extension:{}", installation.installation_id)
            }
            Feed::Builds => {
                if !caller.may(&[BUILDS_READ]) {
                    return Err(ApiError::Forbidden("builds.read required".into()));
                }
                if let Some(project) = filter.project() {
                    crate::project_routes::project(state, &repo, project).await?;
                }
                format!("ci_ledger:{}", repo.id)
            }
        };
        Ok(Self { repo, feed, id })
    }

    async fn page(&self, state: &GatewayState, after: Option<u64>) -> anyhow::Result<WebhookPage> {
        let action = ReadWebhookEvents { after };
        let pool = self.repo.pool.clone();
        match self.feed {
            Feed::Repository => {
                repo_handle(&state.client, &self.repo.id, pool)?
                    .send(action)
                    .await
            }
            Feed::Pulls => {
                let id = self
                    .id
                    .strip_prefix("extension:")
                    .expect("resolved installation");
                extension_handle(&state.client, id, pool)?
                    .send(action)
                    .await
            }
            Feed::Builds => {
                ci_ledger_handle(&state.client, &self.repo.id, pool)?
                    .send(action)
                    .await
            }
        }
    }
}

fn lookup(account: &str, url: &str, filter: &Filter) -> store::Lookup {
    let tuple =
        serde_json::to_string(&(account, url, filter)).expect("validated subscription identity");
    store::Lookup {
        id: format!("sub_{}", sha256_hex(&tuple)),
        account: account.to_owned(),
        callback_hash: sha256_hex(url),
    }
}

pub(crate) struct Client<'a> {
    state: &'a GatewayState,
    session: &'a McpSession,
    hooks: &'a Webhooks,
}

impl<'a> Client<'a> {
    pub(super) fn new(state: &'a GatewayState, session: &'a McpSession) -> Option<Self> {
        let hooks = state.access.mcp.as_ref()?.webhooks.as_ref()?;
        Some(Self {
            state,
            session,
            hooks,
        })
    }

    pub(super) fn definitions(&self) -> impl Iterator<Item = Value> + use<> {
        events::definitions(self.session.user.write)
    }

    fn now(&self) -> i64 {
        self.state.access.config.clock.now_ms()
    }

    pub(super) async fn handle(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let invalid = || RpcError::new(-32602, "Invalid webhook parameters");
        let Params {
            name,
            arguments,
            delivery,
            cursor,
            ttl_ms,
            ..
        } = serde_json::from_value(params.unwrap_or_default()).map_err(|_| invalid())?;
        if delivery.mode != "webhook" || ttl_ms.is_some_and(|ttl| ttl <= 0) {
            return Err(invalid());
        }
        let filter = Filter::parse(name, arguments)?;
        let url = callback::endpoint(&delivery.url).map_err(callback::Failure::rpc)?;
        let key = lookup(&self.session.principal.account, url.as_str(), &filter);
        let identity = identity_handle(&self.state.client).map_err(unavailable)?;
        if method == "events/unsubscribe" {
            // The owner can always stop delivery, even if the source is gone.
            identity
                .send(store::Unsubscribe {
                    id: key.id,
                    account: key.account,
                })
                .await
                .map_err(unavailable)?;
            return Ok(json!({}));
        }

        let secret = Zeroizing::new(delivery.secret.ok_or_else(invalid)?);
        let mut keys = Keys::parse(&secret)?;
        let requested = cursor
            .as_deref()
            .map(|value| parse_cursor(value).ok_or_else(invalid))
            .transpose()?;
        let repo = mcp_oauth::resolve_mcp_repo(self.state, self.session, &filter.repository)
            .await
            .map_err(lookup_error)?;
        let source = Source::resolve(self.state, &self.session.principal, repo, &filter)
            .await
            .map_err(lookup_error)?;
        let found = identity.send(key.clone()).await.map_err(unavailable)?;
        let mut expected = None;
        let now = self.now();
        let (after, truncated) = if let Some(current) = found.current {
            if current.source != source.id {
                return Err(RpcError::new(
                    -32023,
                    "Subscription source changed. Unsubscribe first.",
                ));
            }
            let old = self
                .hooks
                .open(&key.id, &current.sealed)
                .map_err(unavailable)?;
            keys.rotate(old.keys, now);
            expected = Some(current.revision);
            // The actor returns its acknowledged cursor atomically. A refresh never lets the
            // caller jump over a pending retry or rewind a successfully processed event.
            (0, requested.is_some_and(|cursor| cursor.s != source.id))
        } else {
            // Take the snapshot before the challenge so changes during verification are delivered.
            let latest = source
                .page(self.state, None)
                .await
                .map_err(unavailable)?
                .through;
            match requested {
                None => (latest, false),
                Some(cursor) if cursor.s == source.id && cursor.a <= latest => (cursor.a, false),
                Some(_) => (latest, true),
            }
        };
        let verified_at = match found.verified_at {
            Some(at) if at <= now && now - at < VERIFIED_MS => at,
            _ => {
                let _permit = self
                    .hooks
                    .challenges
                    .try_acquire()
                    .map_err(|_| RpcError::new(-32000, "Too many outstanding challenges"))?;
                callback::verify(&*self.hooks.transport, &url, &key.id, &keys, now)
                    .await
                    .map_err(callback::Failure::rpc)?;
                self.now()
            }
        };
        let target = Target {
            filter,
            repo_id: source.repo.id,
            write: self.session.user.write,
            url: url.to_string(),
            keys,
        };
        let id = key.id.clone();
        let expires_at = self
            .now()
            .saturating_add(ttl_ms.unwrap_or(DAY_MS).min(DAY_MS));
        let result = identity
            .send(store::Subscribe {
                key,
                session_id: self.session.session_id.clone(),
                expected,
                verified_at,
                expires_at,
                source: source.id.clone(),
                sealed: self.hooks.seal(&id, &target).map_err(unavailable)?,
                after,
            })
            .await
            .map_err(unavailable)?;
        match result {
            store::Granted::Saved(after) => Ok(json!({
                "id":id, "refreshBefore":format_iso8601_ms(expires_at),
                "cursor":encode_cursor(&source.id, after), "truncated": truncated,
            })),
            store::Granted::Changed => Err(RpcError::new(-32000, "Subscription changed. Retry.")),
            store::Granted::Denied => Err(RpcError::new(-32024, "Forbidden")),
            store::Granted::Full => Err(RpcError::new(-32000, "Subscription limit reached")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscription_identity_is_canonical_and_binds_the_encrypted_target() {
        let parse = |args: &str| {
            Filter::parse(
                "pull.updated".into(),
                serde_json::from_str(args).expect("arguments"),
            )
            .expect("filter")
        };
        let first = parse(r#"{"number":36,"repository":"acme/web","state":"open"}"#);
        let second = parse(r#"{"state":"open","repository":"acme/web","number":36}"#);
        let url = callback::endpoint("https://Receiver.example:443/events").expect("URL");
        let id = lookup("alice", url.as_str(), &first).id;
        assert_eq!(
            lookup("alice", "https://receiver.example/events", &second).id,
            id
        );
        assert_ne!(lookup("bob", url.as_str(), &first).id, id);
        assert_ne!(
            lookup("alice", "https://receiver.example/other", &first).id,
            id
        );
        let hooks = |byte| Webhooks {
            sealer: Sealer::new(&STANDARD.encode([byte; 32]), "test").expect("key"),
            transport: Arc::new(callback::Https),
            challenges: Semaphore::new(1),
        };
        let target = Target {
            filter: first,
            repo_id: "r".into(),
            url: url.to_string(),
            write: false,
            keys: Keys::parse(&format!("whsec_{}", STANDARD.encode([1; 32]))).expect("signing key"),
        };
        let sealed = hooks(2).seal(&id, &target).expect("sealed");
        assert_ne!(sealed, hooks(2).seal(&id, &target).expect("new nonce"));
        assert_eq!(
            hooks(2).open(&id, &sealed).expect("reopened").url,
            url.as_str()
        );
        assert!(hooks(2).open("sub_swapped", &sealed).is_err());
        assert!(hooks(3).open(&id, &sealed).is_err());
    }
}
