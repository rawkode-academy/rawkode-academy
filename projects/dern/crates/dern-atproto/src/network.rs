//! Dern's network ports, implemented against atproto.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use dern_core::cert::AccountRecords;
use dern_core::engine::PERSONAL_SKEY;
use dern_core::membership::Role;
use dern_core::nsid;
use dern_core::pairing::PairingPost;
use dern_core::ports::{
    Directory, PairingMailbox, Publisher, RepoSnapshot, SpacePolicy, VaultSnapshot, VaultTransport,
};
use dern_core::records::{
    DeviceRecord, RawRecord, RevocationRecord, RootRecord, RootRotationRecord, to_value,
};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Semaphore};

use crate::credential::SpaceCredentials;
use crate::identity::{self, DidResolver};
use crate::xrpc::Session;

const MAX_PAGES: usize = 1_000;
const MAX_RECORDS: usize = 100_000;
const MAX_SNAPSHOT_CONCURRENCY: usize = 8;

/// [`Directory`], [`Publisher`] and [`VaultTransport`] over atproto.
#[derive(Clone)]
pub struct AtprotoNetwork {
    session: Session,
    resolver: Arc<dyn DidResolver>,
    credentials: Arc<SpaceCredentials>,
    policies: Arc<Mutex<HashMap<VaultRef, SpacePolicy>>>,
}

impl AtprotoNetwork {
    /// Wraps a signed-in session.
    pub fn new(session: Session, resolver: Arc<dyn DidResolver>) -> Self {
        Self {
            session,
            resolver,
            credentials: Arc::new(SpaceCredentials::new()),
            policies: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// The underlying session.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The DID resolver used by this network adapter.
    #[must_use]
    pub fn resolver(&self) -> &dyn DidResolver {
        self.resolver.as_ref()
    }

    async fn record_policy(&self, vault: &VaultRef, policy: SpacePolicy) {
        self.policies.lock().await.insert(vault.clone(), policy);
    }

    async fn is_personal_vault(&self, vault: &VaultRef) -> bool {
        if vault.authority() != self.session.did() {
            return false;
        }
        match self.policies.lock().await.get(vault).copied() {
            Some(SpacePolicy::Personal) => true,
            Some(SpacePolicy::Members) => false,
            None => vault.skey() == PERSONAL_SKEY,
        }
    }

    async fn put_public(&self, collection: &str, rkey: &str, record: Value) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.repo.putRecord",
                &json!({
                    "repo": self.session.did(),
                    "collection": collection,
                    "rkey": rkey,
                    "record": record,
                    "validate": false,
                }),
            )
            .await
            .map(|_| ())
    }

    async fn list_public<T: serde::de::DeserializeOwned>(
        &self,
        pds: &str,
        did: &str,
        collection: &str,
    ) -> Result<Vec<T>> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "{collection}: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("repo", did), ("collection", collection), ("limit", "100")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = self
                .session
                .xrpc()
                .query(
                    pds,
                    "com.atproto.repo.listRecords",
                    &params,
                    HeaderMap::new(),
                )
                .await?;
            let records = res["records"]
                .as_array()
                .ok_or_else(|| Error::malformed("listRecords", "missing records array"))?;
            for rec in records {
                if out.len() >= MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "{collection}: pagination exceeded {MAX_RECORDS} records"
                    )));
                }
                let value: T = serde_json::from_value(rec["value"].clone())
                    .map_err(|e| Error::malformed("public record", e))?;
                out.push(value);
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(format!(
                            "{collection}: pagination cursor cycle detected"
                        )));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => return Ok(out),
            }
        }
    }

    async fn query_with_space_credential(
        &self,
        vault: &VaultRef,
        host: &str,
        audience: &str,
        nsid: &str,
        params: &[(&str, &str)],
    ) -> Result<Value> {
        for attempt in 0..2 {
            let cred = self
                .credentials
                .credential(&self.session, self.resolver.as_ref(), vault)
                .await?;
            let headers = self.credentials.headers(&cred, audience)?;
            match self.session.xrpc().query(host, nsid, params, headers).await {
                Ok(v) => return Ok(v),
                Err(
                    e @ (Error::NotAuthorized(_)
                    | Error::Port {
                        port: "session-expired",
                        ..
                    }),
                ) if attempt == 0 => {
                    let _ = &e;
                    self.credentials.invalidate(vault).await;
                }
                Err(e) => return Err(e),
            }
        }
        Err(Error::NotAuthorized("space credential rejected".into()))
    }

    /// Lists a repo's records in a space, authenticated either by the
    /// session (own repo) or by a space credential (anyone else's).
    async fn list_space_records(
        &self,
        vault: Option<&VaultRef>,
        space: &str,
        repo: &str,
        use_credential: bool,
    ) -> Result<Vec<RawRecord>> {
        let pds = if repo == self.session.did() {
            self.session.pds().to_owned()
        } else {
            self.resolver.pds_endpoint(repo).await?
        };
        let mut out = Vec::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "space.listRecords: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("space", space), ("repo", repo), ("limit", "1000")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = if use_credential {
                let vault = vault.ok_or_else(|| {
                    Error::Protocol("space credential requested without VaultRef".into())
                })?;
                self.query_with_space_credential(
                    vault,
                    &pds,
                    repo,
                    "com.atproto.space.listRecords",
                    &params,
                )
                .await?
            } else {
                self.session
                    .query("com.atproto.space.listRecords", &params)
                    .await?
            };
            let records = res["records"]
                .as_array()
                .ok_or_else(|| Error::malformed("space.listRecords", "missing records array"))?;
            for rec in records {
                if out.len() >= MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "space.listRecords: pagination exceeded {MAX_RECORDS} records"
                    )));
                }
                out.push(RawRecord {
                    collection: rec["collection"].as_str().unwrap_or_default().to_owned(),
                    rkey: rec["rkey"].as_str().unwrap_or_default().to_owned(),
                    value: rec["value"].clone(),
                });
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(
                            "space.listRecords: pagination cursor cycle detected".into(),
                        ));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => return Ok(out),
            }
        }
    }

    /// The writer set of a space, from its host, with each writer's
    /// current repo revision.
    async fn writers(&self, vault: &VaultRef) -> Result<BTreeMap<String, Option<String>>> {
        let host = self.resolver.pds_endpoint(vault.authority()).await?;
        let mut live = BTreeMap::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "space.listWriters: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("space", vault.as_str()), ("limit", "1000")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = self
                .query_with_space_credential(
                    vault,
                    &host,
                    vault.authority(),
                    "com.atproto.space.listWriters",
                    &params,
                )
                .await?;
            let repos = res["repos"]
                .as_array()
                .ok_or_else(|| Error::malformed("space.listWriters", "missing repos array"))?;
            for w in repos {
                let Some(repo) = w["repo"].as_str() else {
                    continue;
                };
                if live.len() >= MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "space.listWriters: exceeded {MAX_RECORDS} entries"
                    )));
                }
                let removed = w["$type"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("#repoRemoved"));
                let rev = w["repoRev"].as_str().map(str::to_owned);
                live.insert(repo.to_owned(), (!removed).then_some(rev));
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(
                            "space.listWriters: pagination cursor cycle detected".into(),
                        ));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => break,
            }
        }
        Ok(live
            .into_iter()
            .filter_map(|(d, rev)| rev.map(|r| (d, r)))
            .collect())
    }

    /// The revision of this account's own repo in a space, or `None` if
    /// the host will not say.
    async fn own_rev(&self, vault: &VaultRef) -> Option<String> {
        let res = self
            .session
            .query(
                "com.atproto.space.getLatestCommit",
                &[("space", vault.as_str()), ("repo", self.session.did())],
            )
            .await
            .ok()?;
        res["commit"]["rev"].as_str().map(str::to_owned)
    }

    /// One repo of a snapshot: reused from `previous` if its revision is
    /// unchanged, or else listed.
    async fn repo_snapshot(
        &self,
        vault: &VaultRef,
        did: String,
        rev: Option<String>,
        use_credential: bool,
        previous: Option<&VaultSnapshot>,
    ) -> Result<RepoSnapshot> {
        if rev.is_some()
            && let Some(prev) = previous
                .and_then(|p| p.repos.iter().find(|r| r.did == did))
                .filter(|r| r.rev == rev)
        {
            return Ok(prev.clone());
        }
        let own = did == self.session.did();
        let records = match self
            .list_space_records(Some(vault), vault.as_str(), &did, use_credential && !own)
            .await
        {
            Err(Error::NotFound(_)) if own => vec![],
            other => other?,
        };
        Ok(RepoSnapshot { did, records, rev })
    }
}

#[async_trait]
impl Directory for AtprotoNetwork {
    async fn resolve_handle(&self, handle: &str) -> Result<String> {
        let allow_local = self.session.xrpc().allow_insecure_local();
        let handle = handle.strip_prefix('@').unwrap_or(handle);
        identity::validate_handle(handle)?;
        let did =
            match identity::resolve_handle(self.session.xrpc(), self.session.pds(), handle).await {
                Ok(did) => did,
                Err(pds_err) => identity::resolve_handle_well_known(self.session.xrpc(), handle)
                    .await
                    .map_err(|_| pds_err)?,
            };
        identity::verify_handle_did(self.resolver.as_ref(), handle, &did, allow_local).await
    }

    async fn account_records(&self, did: &str) -> Result<AccountRecords> {
        identity::validate_did(did, self.session.xrpc().allow_insecure_local())?;
        let pds = self.resolver.pds_endpoint(did).await?;
        let root = match self
            .session
            .xrpc()
            .query(
                &pds,
                "com.atproto.repo.getRecord",
                &[("repo", did), ("collection", nsid::ROOT), ("rkey", "self")],
                HeaderMap::new(),
            )
            .await
        {
            Ok(res) => Some(
                serde_json::from_value(res["value"].clone())
                    .map_err(|e| Error::malformed("root record", e))?,
            ),
            Err(Error::NotFound(_)) => None,
            Err(e) => return Err(e),
        };
        Ok(AccountRecords {
            root,
            devices: self.list_public(&pds, did, nsid::DEVICE).await?,
            revocations: self.list_public(&pds, did, nsid::REVOCATION).await?,
            root_rotations: self.list_public(&pds, did, nsid::ROOT_ROTATION).await?,
        })
    }
}

#[async_trait]
impl Publisher for AtprotoNetwork {
    fn did(&self) -> &str {
        self.session.did()
    }

    async fn publish_root(&self, record: &RootRecord) -> Result<()> {
        self.put_public(nsid::ROOT, "self", to_value(record)).await
    }

    async fn publish_root_rotation(&self, record: &RootRotationRecord) -> Result<()> {
        self.put_public(
            nsid::ROOT_ROTATION,
            &RootRotationRecord::rkey_for(record.seq),
            to_value(record),
        )
        .await
    }

    async fn publish_device(&self, record: &DeviceRecord) -> Result<()> {
        self.put_public(nsid::DEVICE, &record.device_id.0, to_value(record))
            .await
    }

    async fn publish_revocation(&self, record: &RevocationRecord) -> Result<()> {
        self.put_public(nsid::REVOCATION, &record.device_id.0, to_value(record))
            .await
    }
}

#[async_trait]
impl VaultTransport for AtprotoNetwork {
    async fn create_vault(&self, skey: Option<&str>, policy: SpacePolicy) -> Result<VaultRef> {
        let policy_json = match policy {
            SpacePolicy::Personal => json!({ "$type": "com.atproto.personalspace.policy" }),
            SpacePolicy::Members => json!({ "$type": "com.atproto.memberspace.policy" }),
        };
        let mut body = json!({ "spaceType": nsid::VAULT_SPACE, "policy": policy_json });
        if let Some(skey) = skey {
            body["skey"] = json!(skey);
        }
        let res = self
            .session
            .procedure("com.atproto.space.createSpace", &body)
            .await?;
        let vault = VaultRef::parse(res["space"].as_str().unwrap_or_default())?;
        self.record_policy(&vault, policy).await;
        Ok(vault)
    }

    async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "space.listSpaces: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("spaceType", nsid::VAULT_SPACE), ("limit", "100")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = self
                .session
                .query("com.atproto.space.listSpaces", &params)
                .await?;
            let spaces = res["spaces"]
                .as_array()
                .ok_or_else(|| Error::malformed("space.listSpaces", "missing spaces array"))?;
            for s in spaces {
                if out.len() >= MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "space.listSpaces: pagination exceeded {MAX_RECORDS} records"
                    )));
                }
                if let Ok(v) = VaultRef::parse(s["space"].as_str().unwrap_or_default()) {
                    if let Some(ty) = s["policy"]["$type"].as_str() {
                        if ty.contains("personalspace") {
                            self.record_policy(&v, SpacePolicy::Personal).await;
                        } else if ty.contains("memberspace") {
                            self.record_policy(&v, SpacePolicy::Members).await;
                        }
                    }
                    out.push(v);
                }
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(
                            "space.listSpaces: pagination cursor cycle detected".into(),
                        ));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => return Ok(out),
            }
        }
    }

    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()> {
        let members: Vec<Value> = members
            .iter()
            .map(|(did, role)| json!({ "did": did, "read": true, "write": role.can_write() }))
            .collect();
        self.session
            .procedure(
                "com.atproto.memberspace.putMembers",
                &json!({ "space": vault.as_str(), "members": members }),
            )
            .await
            .map(|_| ())
    }

    async fn remove_members(&self, vault: &VaultRef, dids: &[String]) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.memberspace.removeMembers",
                &json!({ "space": vault.as_str(), "dids": dids }),
            )
            .await
            .map(|_| ())
    }

    async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.space.putRecord",
                &json!({
                    "space": vault.as_str(),
                    "repo": self.session.did(),
                    "collection": record.collection,
                    "rkey": record.rkey,
                    "record": record.value,
                    "validate": false,
                }),
            )
            .await
            .map(|_| ())
    }

    async fn snapshot(
        &self,
        vault: &VaultRef,
        previous: Option<&VaultSnapshot>,
    ) -> Result<VaultSnapshot> {
        let me = self.session.did().to_owned();
        let personal = self.is_personal_vault(vault).await;
        let mut writers = if personal {
            BTreeMap::new()
        } else {
            // Shared (Members) or non-personal vaults MUST obtain a space
            // credential and fetch the writer set; never swallow errors.
            self.writers(vault).await?
        };
        // Always check our own PDS revision rather than trusting the
        // authority's potentially stale `repoRev`.
        writers.remove(&me);
        let own = self.own_rev(vault).await;

        let sem = Arc::new(Semaphore::new(MAX_SNAPSHOT_CONCURRENCY));
        let repos_iter = std::iter::once((me, own)).chain(writers);
        let use_cred = !personal;
        let repos = futures_util::future::join_all(repos_iter.map(|(did, rev)| {
            let sem = Arc::clone(&sem);
            async move {
                let _permit = sem
                    .acquire()
                    .await
                    .map_err(|_| Error::port("snapshot", "semaphore closed"))?;
                self.repo_snapshot(vault, did, rev, use_cred, previous)
                    .await
            }
        }))
        .await
        .into_iter()
        .collect::<Result<_>>()?;
        Ok(VaultSnapshot {
            vault: vault.clone(),
            repos,
        })
    }
}

impl AtprotoNetwork {
    fn pairing_space(&self, session: &str) -> Result<String> {
        if session.is_empty()
            || session.len() > 128
            || session.contains("..")
            || session
                .bytes()
                .any(|b| b.is_ascii_control() || matches!(b, b'/' | b'\\' | b'?' | b'#' | b' '))
        {
            return Err(Error::malformed("pairing session", "invalid session id"));
        }
        Ok(format!(
            "at:space/{}/{}/{session}",
            self.session.did(),
            nsid::PAIRING_SPACE
        ))
    }
}

#[async_trait]
impl PairingMailbox for AtprotoNetwork {
    async fn open_session(&self, session: &str) -> Result<()> {
        let _ = self.pairing_space(session)?;
        let body = json!({
            "spaceType": nsid::PAIRING_SPACE,
            "skey": session,
            "policy": { "$type": "com.atproto.personalspace.policy" },
        });
        match self
            .session
            .procedure("com.atproto.space.createSpace", &body)
            .await
        {
            // The other device got there first (400 SpaceAlreadyExists or 409 Conflict).
            Ok(_)
            | Err(Error::Port {
                port: "conflict", ..
            }) => Ok(()),
            Err(Error::Protocol(detail)) if detail.contains("SpaceAlreadyExists") => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn post(&self, session: &str, post: &PairingPost) -> Result<()> {
        let space = self.pairing_space(session)?;
        let mut record =
            serde_json::to_value(post).map_err(|e| Error::malformed("pairing message", e))?;
        record["$type"] = json!(nsid::PAIRING_MESSAGE);
        self.session
            .procedure(
                "com.atproto.space.putRecord",
                &json!({
                    "space": space,
                    "repo": self.session.did(),
                    "collection": nsid::PAIRING_MESSAGE,
                    "rkey": format!("{}-{}", post.from.as_str(), post.seq),
                    "record": record,
                    "validate": false,
                }),
            )
            .await
            .map(|_| ())
    }

    async fn posts(&self, session: &str) -> Result<Vec<PairingPost>> {
        let space = self.pairing_space(session)?;
        let me = self.session.did().to_owned();
        Ok(self
            .list_space_records(None, &space, &me, false)
            .await?
            .into_iter()
            .filter(|r| r.collection == nsid::PAIRING_MESSAGE)
            .filter_map(|r| {
                let post: PairingPost = serde_json::from_value(r.value).ok()?;
                (r.rkey == format!("{}-{}", post.from.as_str(), post.seq)).then_some(post)
            })
            .collect())
    }

    async fn close_session(&self, session: &str) -> Result<()> {
        let space = self.pairing_space(session)?;
        match self
            .session
            .procedure("com.atproto.space.deleteSpace", &json!({ "space": space }))
            .await
        {
            Ok(_) | Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;
    use crate::xrpc::Xrpc;

    const DID_A: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

    struct StaticResolver(String);

    #[async_trait]
    impl DidResolver for StaticResolver {
        async fn pds_endpoint(&self, _did: &str) -> Result<String> {
            Ok(self.0.clone())
        }

        async fn handles(&self, _did: &str) -> Result<Vec<String>> {
            Ok(vec!["alice.test".into()])
        }
    }

    async fn mock_session(
        handler: impl Fn(String) -> (u16, String) + Send + Sync + 'static,
    ) -> (AtprotoNetwork, u16) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let handler = Arc::new(handler);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let h = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let (status, body) = h(req);
                    let reason = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        401 => "Unauthorized",
                        409 => "Conflict",
                        _ => "Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        let base = format!("http://localhost:{port}");
        let xrpc = Xrpc::new().with_insecure_local(true);
        let session = Session::login(xrpc, &base, "alice.test", "pw")
            .await
            .unwrap();
        let net = AtprotoNetwork::new(session, Arc::new(StaticResolver(base)));
        (net, port)
    }

    #[tokio::test]
    async fn open_session_handles_http_409_conflict() {
        let (net, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else if req.contains("createSpace") {
                (
                    409,
                    json!({ "error": "SpaceAlreadyExists", "message": "already open" }).to_string(),
                )
            } else {
                (400, "{}".into())
            }
        })
        .await;
        net.open_session("sess123").await.unwrap();
    }

    #[tokio::test]
    async fn list_public_rejects_cursor_cycles_and_malformed_revocations() {
        let (net_cycle, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else if req.contains("getRecord") {
                (
                    400,
                    json!({ "error": "RecordNotFound", "message": "missing" }).to_string(),
                )
            } else if req.contains("cursor=c1") {
                (200, json!({ "records": [], "cursor": "c2" }).to_string())
            } else {
                (200, json!({ "records": [], "cursor": "c1" }).to_string())
            }
        })
        .await;
        let err = net_cycle.account_records(DID_A).await.unwrap_err();
        assert!(err.to_string().contains("cycle"), "{err}");

        let (net_malformed, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else if req.contains("getRecord") {
                (
                    400,
                    json!({ "error": "RecordNotFound", "message": "missing" }).to_string(),
                )
            } else if req.contains(nsid::REVOCATION) {
                (
                    200,
                    json!({ "records": [{ "value": { "corrupt": true } }] }).to_string(),
                )
            } else {
                (200, json!({ "records": [] }).to_string())
            }
        })
        .await;
        assert!(net_malformed.account_records(DID_A).await.is_err());
    }

    #[tokio::test]
    async fn account_records_does_not_swallow_generic_400() {
        let (net, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else {
                (
                    400,
                    json!({ "error": "InvalidRequest", "message": "bad input" }).to_string(),
                )
            }
        })
        .await;
        assert!(net.account_records(DID_A).await.is_err());
    }

    #[tokio::test]
    async fn snapshot_does_not_swallow_shared_vault_credential_errors() {
        let (net, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else if req.contains("getDelegationToken") {
                (
                    401,
                    json!({ "error": "NotAuthorized", "message": "denied" }).to_string(),
                )
            } else {
                (200, json!({ "records": [] }).to_string())
            }
        })
        .await;
        let shared = VaultRef::parse(&format!(
            "at:space/{DID_A}/{}/team-shared",
            nsid::VAULT_SPACE
        ))
        .unwrap();
        assert!(net.snapshot(&shared, None).await.is_err());
    }

    async fn spawn_mock_space_pds() -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::AtomicUsize;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let auth_sync_calls = Arc::new(AtomicUsize::new(0));
        let auth_sync_calls_srv = Arc::clone(&auth_sync_calls);
        let list_writers_calls = Arc::new(AtomicUsize::new(0));
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let sync_c = Arc::clone(&auth_sync_calls_srv);
                let writers_c = Arc::clone(&list_writers_calls);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let (status, body) = mock_space_response(&req, &sync_c, &writers_c);
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        (format!("http://localhost:{port}"), auth_sync_calls)
    }

    fn mock_space_response(
        req: &str,
        sync_c: &std::sync::atomic::AtomicUsize,
        writers_c: &std::sync::atomic::AtomicUsize,
    ) -> (u16, String) {
        use std::sync::atomic::Ordering;

        if req.contains("createSession") {
            (
                200,
                json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
            )
        } else if req.contains("getDelegationToken") {
            (200, json!({ "token": "del-tok" }).to_string())
        } else if req.contains("authorizeSpaceSync") {
            let k = sync_c.fetch_add(1, Ordering::SeqCst) + 1;
            let payload = base64::Engine::encode(
                &base64::engine::general_purpose::URL_SAFE_NO_PAD,
                format!(r#"{{"exp":{}}}"#, 4_102_444_800u64).as_bytes(),
            );
            (
                200,
                json!({ "credential": format!("h.{payload}.sig-{k}") }).to_string(),
            )
        } else if req.contains("listWriters") {
            if writers_c.fetch_add(1, Ordering::SeqCst) == 0 {
                (
                    401,
                    json!({ "error": "NotAuthorized", "message": "stale cred" }).to_string(),
                )
            } else {
                // Authority reports stale rev "rev-old" for DID_A.
                (
                    200,
                    json!({ "repos": [{ "repo": DID_A, "repoRev": "rev-old" }] }).to_string(),
                )
            }
        } else if req.contains("getLatestCommit") {
            (200, json!({ "commit": { "rev": "rev-fresh" } }).to_string())
        } else if req.contains("listRecords") {
            (
                200,
                json!({
                    "records": [{
                        "collection": nsid::ITEM,
                        "rkey": "k1",
                        "value": { "fresh": true }
                    }]
                })
                .to_string(),
            )
        } else {
            (400, "{}".into())
        }
    }

    #[tokio::test]
    async fn snapshot_uses_own_rev_instead_of_authority_stale_rev_and_recovers_on_401() {
        use std::sync::atomic::Ordering;

        let (base, auth_sync_calls) = spawn_mock_space_pds().await;
        let xrpc = Xrpc::new().with_insecure_local(true);
        let session = Session::login(xrpc, &base, "alice.test", "pw")
            .await
            .unwrap();
        let net = AtprotoNetwork::new(session, Arc::new(StaticResolver(base)));
        let shared = VaultRef::parse(&format!(
            "at:space/{DID_A}/{}/team-shared",
            nsid::VAULT_SPACE
        ))
        .unwrap();
        let prev = VaultSnapshot {
            vault: shared.clone(),
            repos: vec![RepoSnapshot {
                did: DID_A.into(),
                records: vec![],
                rev: Some("rev-old".into()),
            }],
        };

        let snap = net.snapshot(&shared, Some(&prev)).await.unwrap();
        // 401 invalidated first credential and re-fetched a second one.
        assert_eq!(auth_sync_calls.load(Ordering::SeqCst), 2);
        // Must have fetched fresh own repo instead of trusting authority's "rev-old".
        assert_eq!(snap.repos[0].rev.as_deref(), Some("rev-fresh"));
        assert_eq!(snap.repos[0].records.len(), 1);
    }
}
