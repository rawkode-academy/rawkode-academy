//! Dern's network ports, implemented against atproto.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use dern_core::cert::AccountRecords;
use dern_core::membership::Role;
use dern_core::nsid;
use dern_core::pairing::PairingPost;
use dern_core::ports::{
    Directory, PairingMailbox, Publisher, RepoSnapshot, SpacePolicy, VaultSnapshot, VaultTransport,
};
use dern_core::records::{DeviceRecord, RawRecord, RevocationRecord, RootRecord, to_value};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use reqwest::header::HeaderMap;
use serde_json::{Value, json};

use crate::credential::SpaceCredentials;
use crate::identity::{self, DidResolver};
use crate::xrpc::Session;

/// [`Directory`], [`Publisher`] and [`VaultTransport`] over atproto.
#[derive(Clone)]
pub struct AtprotoNetwork {
    session: Session,
    resolver: Arc<dyn DidResolver>,
    credentials: Arc<SpaceCredentials>,
}

impl AtprotoNetwork {
    /// Wraps a signed-in session.
    pub fn new(session: Session, resolver: Arc<dyn DidResolver>) -> Self {
        Self {
            session,
            resolver,
            credentials: Arc::new(SpaceCredentials::new()),
        }
    }

    /// The underlying session.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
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
        loop {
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
            for rec in res["records"].as_array().into_iter().flatten() {
                if let Ok(v) = serde_json::from_value(rec["value"].clone()) {
                    out.push(v);
                }
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() && c != cursor => c.clone_into(&mut cursor),
                _ => return Ok(out),
            }
        }
    }

    /// Lists a repo's records in a space, authenticated either by the
    /// session (own repo) or by a space credential (anyone else's).
    async fn list_space_records(
        &self,
        space: &str,
        repo: &str,
        credential: Option<&str>,
    ) -> Result<Vec<RawRecord>> {
        let pds = if repo == self.session.did() {
            self.session.pds().to_owned()
        } else {
            self.resolver.pds_endpoint(repo).await?
        };
        let mut out = Vec::new();
        let mut cursor = String::new();
        loop {
            let mut params = vec![("space", space), ("repo", repo), ("limit", "1000")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = match credential {
                None => {
                    self.session
                        .query("com.atproto.space.listRecords", &params)
                        .await?
                }
                Some(cred) => {
                    // Repo reads are addressed to the repo's account; writer
                    // listings to the space authority.
                    let headers = self.credentials.headers(cred, repo);
                    self.session
                        .xrpc()
                        .query(&pds, "com.atproto.space.listRecords", &params, headers)
                        .await?
                }
            };
            for rec in res["records"].as_array().into_iter().flatten() {
                out.push(RawRecord {
                    collection: rec["collection"].as_str().unwrap_or_default().to_owned(),
                    rkey: rec["rkey"].as_str().unwrap_or_default().to_owned(),
                    value: rec["value"].clone(),
                });
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() && c != cursor => c.clone_into(&mut cursor),
                _ => return Ok(out),
            }
        }
    }

    /// The writer set of a space, from its host.
    async fn writers(&self, vault: &VaultRef, credential: &str) -> Result<Vec<String>> {
        let host = self.resolver.pds_endpoint(vault.authority()).await?;
        let mut live = BTreeMap::new();
        let mut cursor = String::new();
        loop {
            let mut params = vec![("space", vault.as_str()), ("limit", "1000")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let headers = self.credentials.headers(credential, vault.authority());
            let res = self
                .session
                .xrpc()
                .query(&host, "com.atproto.space.listWriters", &params, headers)
                .await?;
            for w in res["repos"].as_array().into_iter().flatten() {
                let Some(repo) = w["repo"].as_str() else {
                    continue;
                };
                let removed = w["$type"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("#repoRemoved"));
                live.insert(repo.to_owned(), !removed);
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() && c != cursor => c.clone_into(&mut cursor),
                _ => break,
            }
        }
        Ok(live
            .into_iter()
            .filter(|(_, alive)| *alive)
            .map(|(d, _)| d)
            .collect())
    }
}

#[async_trait]
impl Directory for AtprotoNetwork {
    async fn resolve_handle(&self, handle: &str) -> Result<String> {
        let handle = handle.trim_start_matches('@');
        match identity::resolve_handle(self.session.xrpc(), self.session.pds(), handle).await {
            Ok(did) => Ok(did),
            Err(pds_err) => identity::resolve_handle_well_known(handle)
                .await
                .map_err(|_| pds_err),
        }
    }

    async fn account_records(&self, did: &str) -> Result<AccountRecords> {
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
            Err(Error::NotFound(_) | Error::Protocol(_)) => None,
            Err(e) => return Err(e),
        };
        Ok(AccountRecords {
            root,
            devices: self.list_public(&pds, did, nsid::DEVICE).await?,
            revocations: self.list_public(&pds, did, nsid::REVOCATION).await?,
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
        let policy = match policy {
            SpacePolicy::Personal => json!({ "$type": "com.atproto.personalspace.policy" }),
            SpacePolicy::Members => json!({ "$type": "com.atproto.memberspace.policy" }),
        };
        let mut body = json!({ "spaceType": nsid::VAULT_SPACE, "policy": policy });
        if let Some(skey) = skey {
            body["skey"] = json!(skey);
        }
        let res = self
            .session
            .procedure("com.atproto.space.createSpace", &body)
            .await?;
        VaultRef::parse(res["space"].as_str().unwrap_or_default())
    }

    async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        loop {
            let mut params = vec![("spaceType", nsid::VAULT_SPACE), ("limit", "100")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = self
                .session
                .query("com.atproto.space.listSpaces", &params)
                .await?;
            for s in res["spaces"].as_array().into_iter().flatten() {
                if let Ok(v) = VaultRef::parse(s["space"].as_str().unwrap_or_default()) {
                    out.push(v);
                }
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() && c != cursor => c.clone_into(&mut cursor),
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

    async fn snapshot(&self, vault: &VaultRef) -> Result<VaultSnapshot> {
        let me = self.session.did().to_owned();
        let mut repos = vec![RepoSnapshot {
            did: me.clone(),
            records: self
                .list_space_records(vault.as_str(), &me, None)
                .await
                .or_else(|e| match e {
                    Error::NotFound(_) => Ok(vec![]),
                    e => Err(e),
                })?,
        }];
        let credential = self
            .credentials
            .credential(&self.session, self.resolver.as_ref(), vault)
            .await;
        match credential {
            Ok(cred) => {
                for writer in self.writers(vault, &cred).await? {
                    if writer != me {
                        let records = self
                            .list_space_records(vault.as_str(), &writer, Some(&cred))
                            .await?;
                        repos.push(RepoSnapshot {
                            did: writer,
                            records,
                        });
                    }
                }
            }
            // A personal space has no other writers to read.
            Err(_) if vault.authority() == me => {}
            Err(e) => return Err(e),
        }
        Ok(VaultSnapshot {
            vault: vault.clone(),
            repos,
        })
    }
}

impl AtprotoNetwork {
    fn pairing_space(&self, session: &str) -> String {
        format!(
            "at:space/{}/{}/{session}",
            self.session.did(),
            nsid::PAIRING_SPACE
        )
    }
}

#[async_trait]
impl PairingMailbox for AtprotoNetwork {
    async fn open_session(&self, session: &str) -> Result<()> {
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
            Ok(_) => Ok(()),
            // The other device got there first.
            Err(Error::Protocol(detail)) if detail.contains("SpaceAlreadyExists") => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn post(&self, session: &str, post: &PairingPost) -> Result<()> {
        let mut record =
            serde_json::to_value(post).map_err(|e| Error::malformed("pairing message", e))?;
        record["$type"] = json!(nsid::PAIRING_MESSAGE);
        self.session
            .procedure(
                "com.atproto.space.putRecord",
                &json!({
                    "space": self.pairing_space(session),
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
        let me = self.session.did().to_owned();
        Ok(self
            .list_space_records(&self.pairing_space(session), &me, None)
            .await?
            .into_iter()
            .filter(|r| r.collection == nsid::PAIRING_MESSAGE)
            .filter_map(|r| serde_json::from_value(r.value).ok())
            .collect())
    }

    async fn close_session(&self, session: &str) -> Result<()> {
        match self
            .session
            .procedure(
                "com.atproto.space.deleteSpace",
                &json!({ "space": self.pairing_space(session) }),
            )
            .await
        {
            Ok(_) | Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
}
