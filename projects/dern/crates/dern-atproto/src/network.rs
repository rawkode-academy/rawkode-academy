//! Dern's network ports, implemented against atproto.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use dern_core::audit_log::AuditEntry;
use dern_core::encoding::sha256;
use dern_core::engine::PERSONAL_SKEY;
use dern_core::introduction::{IntroductionPost, IntroductionRole};
use dern_core::membership::Role;
use dern_core::nsid;
use dern_core::pairing::PairingPost;
use dern_core::ports::{
    Directory, IntroductionMailbox, MAX_BATCH_WRITES, PairingMailbox, Publisher,
    RecordPrecondition, RepoDelta, RepoSnapshot, SpacePolicy, SyncCursor, UploadedBlob,
    VaultSnapshot, VaultTransport,
};
use dern_core::records::RawRecord;
use dern_core::shamir::RecoveryShareRecord;
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, Semaphore};

use crate::credential::SpaceCredentials;
use crate::endpoint::MAX_BLOB_BYTES;
use crate::identity::{self, DidResolver};
use crate::xrpc::Session;

const MAX_PAGES: usize = 1_000;
const MAX_RECORDS: usize = 100_000;
const MAX_SNAPSHOT_CONCURRENCY: usize = 8;

// TIDs sort in their base32 alphabet. listRepoOps.since is exclusive.
fn preceding_tid(rev: &str) -> Option<String> {
    const DIGITS: &[u8] = b"234567abcdefghijklmnopqrstuvwxyz";
    let mut bytes = rev.as_bytes().to_vec();
    if bytes.len() != 13 || !bytes.iter().all(|b| DIGITS.contains(b)) {
        return None;
    }
    for b in bytes.iter_mut().rev() {
        let index = DIGITS.iter().position(|x| x == b)?;
        if index != 0 {
            *b = DIGITS[index - 1];
            return String::from_utf8(bytes).ok();
        }
        *b = b'z';
    }
    None
}

#[derive(Default)]
struct SpaceOps {
    last: String,
    count: usize,
    changes: BTreeMap<(String, String), Option<Value>>,
}

impl SpaceOps {
    fn extend(&mut self, ops: &[Value], start: &str, head: &str) -> Option<()> {
        for op in ops {
            let rev = op["rev"].as_str()?;
            if self.count >= MAX_RECORDS
                || (self.count == 0 && rev != start)
                || rev < self.last.as_str()
                || rev > head
            {
                return None;
            }
            self.count += 1;
            rev.clone_into(&mut self.last);
            if rev == start {
                continue;
            }
            let key = (
                op["collection"].as_str()?.to_owned(),
                op["rkey"].as_str()?.to_owned(),
            );
            // The host omits superseded values. Only the final operation
            // for each path must contain the current value (or a deletion).
            let value = match op.get("cid")? {
                Value::Null if op.get("value").is_none() => None,
                Value::String(cid) if !cid.is_empty() => Some(op["value"].clone()),
                _ => return None,
            };
            self.changes.insert(key, value);
        }
        Some(())
    }

    fn finish(self, base: &SyncCursor, head: &str) -> Option<RepoDelta> {
        if self.last != head || self.changes.is_empty() {
            return None;
        }
        let mut cursor = base.clone();
        cursor.rev = Some(head.to_owned());
        cursor.last_rkeys.clear();
        let mut upserted = Vec::new();
        let mut deleted = Vec::new();
        for ((collection, rkey), value) in self.changes {
            match value {
                None => deleted.push((collection, rkey)),
                Some(value) if value.is_object() => upserted.push(RawRecord {
                    collection,
                    rkey,
                    value,
                }),
                _ => return None,
            }
        }
        Some(RepoDelta::Incremental {
            upserted,
            deleted,
            rev: cursor.rev.clone(),
            cursor,
        })
    }
}

const PUBLIC_DERN_COLLECTIONS: [&str; 4] = [
    nsid::ROOT,
    nsid::ROOT_ROTATION,
    nsid::DEVICE,
    nsid::REVOCATION,
];

fn is_dern_space_collection(collection: &str) -> bool {
    collection.starts_with("academy.rawkode.dern.")
}

/// Non-destructive inventory of Dern records and spaces on a PDS for one account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdsPurgePlan {
    /// Account DID targeted by the plan.
    pub did: String,
    /// Number of public Dern records found per collection NSID.
    pub public_records: BTreeMap<String, usize>,
    /// Owned Dern vault space references (`at:space/...`) discovered on the PDS.
    pub owned_vault_spaces: Vec<String>,
    /// Owned Dern pairing space references (`at:space/...`) discovered on the PDS.
    pub pairing_spaces: Vec<String>,
    /// Shared Dern vault space references owned by other DIDs that appear in `listSpaces`.
    pub shared_vault_spaces: Vec<String>,
    /// The account's identity space (`at:space/...`), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_space: Option<String>,
    /// Total number of own records across all discovered vault, pairing and
    /// identity spaces.
    pub own_space_record_count: usize,
}

impl PdsPurgePlan {
    /// Total count of public Dern records across all public collections.
    #[must_use]
    pub fn total_public_records(&self) -> usize {
        self.public_records.values().copied().sum()
    }

    /// Returns `true` when no public records, owned spaces, shared spaces, or
    /// own space records were found.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.total_public_records() == 0
            && self.owned_vault_spaces.is_empty()
            && self.pairing_spaces.is_empty()
            && self.shared_vault_spaces.is_empty()
            && self.identity_space.is_none()
            && self.own_space_record_count == 0
    }
}

/// Outcome of purging Dern records and owned spaces from an account's PDS.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdsPurgeReport {
    /// Account DID whose PDS records and owned spaces were purged.
    pub did: String,
    /// Number of public repo records deleted across Dern collections.
    pub deleted_public_records: usize,
    /// Number of own records deleted inside vault and pairing spaces.
    pub deleted_space_records: usize,
    /// Owned vault space references (`at:space/...`) deleted from the PDS.
    pub deleted_vault_spaces: Vec<String>,
    /// Owned pairing space references (`at:space/...`) deleted from the PDS.
    pub deleted_pairing_spaces: Vec<String>,
    /// Shared vault space references owned by other DIDs that were left intact.
    pub skipped_shared_spaces: Vec<String>,
    /// The identity space deleted from the PDS, if there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_identity_space: Option<String>,
}

impl PdsPurgeReport {
    /// Returns `true` when no records or spaces were deleted and no shared spaces
    /// were skipped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.deleted_public_records == 0
            && self.deleted_space_records == 0
            && self.deleted_vault_spaces.is_empty()
            && self.deleted_pairing_spaces.is_empty()
            && self.skipped_shared_spaces.is_empty()
            && self.deleted_identity_space.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSpaceRef {
    raw: String,
    authority: String,
}

struct PurgeInventory {
    did: String,
    public_records: BTreeMap<String, Vec<String>>,
    owned_vault_spaces: BTreeMap<String, Vec<(String, String)>>,
    pairing_spaces: BTreeMap<String, Vec<(String, String)>>,
    shared_spaces: BTreeMap<String, Vec<(String, String)>>,
    identity_space: Option<(String, Vec<(String, String)>)>,
}

fn validate_nsid(nsid: &str) -> Result<()> {
    if nsid.is_empty()
        || nsid.len() > 317
        || !nsid.contains('.')
        || nsid.starts_with('.')
        || nsid.ends_with('.')
        || nsid.contains("..")
        || !nsid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return Err(Error::malformed(
            "nsid",
            format!("invalid collection NSID: {nsid}"),
        ));
    }
    Ok(())
}

fn validate_rkey(rkey: &str) -> Result<()> {
    if rkey.is_empty()
        || rkey.len() > 512
        || rkey == "."
        || rkey == ".."
        || rkey.contains("..")
        || !rkey
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'~' | b'-'))
    {
        return Err(Error::malformed("rkey", format!("invalid rkey: {rkey}")));
    }
    Ok(())
}

fn validate_skey(skey: &str) -> Result<()> {
    if skey.is_empty()
        || skey.len() > 256
        || skey == "."
        || skey.contains("..")
        || skey
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '?' | '#' | '\\' | '/'))
    {
        return Err(Error::malformed(
            "space key",
            format!("invalid space key: {skey}"),
        ));
    }
    Ok(())
}

fn parse_at_uri(uri: &str) -> Result<(&str, &str, &str)> {
    let rest = uri
        .strip_prefix("at://")
        .ok_or_else(|| Error::malformed("at-uri", format!("must start with at://: {uri}")))?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [did, collection, rkey] = parts.as_slice() else {
        return Err(Error::malformed(
            "at-uri",
            format!("expected at://<did>/<collection>/<rkey>: {uri}"),
        ));
    };
    if did.is_empty() || collection.is_empty() || rkey.is_empty() {
        return Err(Error::malformed(
            "at-uri",
            format!("empty component in AT-URI: {uri}"),
        ));
    }
    Ok((*did, *collection, *rkey))
}

fn extract_public_rkey(
    rec: &Value,
    expected_did: &str,
    expected_collection: &str,
) -> Result<String> {
    let uri_rkey = match rec.get("uri") {
        Some(Value::String(uri)) => {
            let (did, coll, rkey) = parse_at_uri(uri)?;
            if did != expected_did {
                return Err(Error::Protocol(format!(
                    "listRecords returned record for {did} instead of {expected_did}"
                )));
            }
            if coll != expected_collection {
                return Err(Error::Protocol(format!(
                    "listRecords returned collection {coll} instead of {expected_collection}"
                )));
            }
            validate_rkey(rkey)?;
            Some(rkey.to_owned())
        }
        Some(Value::Null) | None => None,
        Some(_) => return Err(Error::malformed("listRecords", "non-string record uri")),
    };

    let fallback_rkey = match rec.get("rkey") {
        Some(Value::String(rkey)) => {
            validate_rkey(rkey)?;
            Some(rkey.to_owned())
        }
        Some(Value::Null) | None => None,
        Some(_) => return Err(Error::malformed("listRecords", "non-string record rkey")),
    };

    match (uri_rkey, fallback_rkey) {
        (Some(u), Some(r)) if u != r => Err(Error::Protocol(format!(
            "listRecords record uri rkey {u} disagrees with rkey {r}"
        ))),
        (Some(u), _) => Ok(u),
        (None, Some(r)) => Ok(r),
        (None, None) => Err(Error::malformed(
            "listRecords",
            "record missing uri and rkey",
        )),
    }
}

fn extract_space_record_ref(rec: &Value, expected_did: &str) -> Result<(String, String)> {
    let explicit = match (rec.get("collection"), rec.get("rkey")) {
        (Some(Value::String(coll)), Some(Value::String(rkey))) => {
            validate_nsid(coll)?;
            validate_rkey(rkey)?;
            Some((coll.clone(), rkey.clone()))
        }
        (Some(Value::Null) | None, Some(Value::Null) | None) => None,
        _ => {
            return Err(Error::malformed(
                "space.listRecords",
                "invalid or partial collection/rkey fields",
            ));
        }
    };

    if let Some(uri_val) = rec.get("uri")
        && !uri_val.is_null()
    {
        let uri = uri_val
            .as_str()
            .ok_or_else(|| Error::malformed("space.listRecords", "non-string record uri"))?;
        if uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(Error::malformed(
                "space.listRecords",
                "invalid characters in record uri",
            ));
        }
        if uri.starts_with("at://") {
            let (did, coll, rkey) = parse_at_uri(uri)?;
            if did != expected_did {
                return Err(Error::Protocol(format!(
                    "space.listRecords returned record for {did} instead of {expected_did}"
                )));
            }
            validate_nsid(coll)?;
            validate_rkey(rkey)?;
            if let Some((exp_coll, exp_rkey)) = &explicit {
                if exp_coll != coll || exp_rkey != rkey {
                    return Err(Error::Protocol(
                        "space.listRecords record uri disagrees with collection/rkey".into(),
                    ));
                }
            } else {
                return Ok((coll.to_owned(), rkey.to_owned()));
            }
        } else if explicit.is_none() {
            if let Some(rest) = uri.strip_prefix("at:space/") {
                let parts: Vec<&str> = rest.split('/').collect();
                let [_auth, _space_type, _skey, did, coll, rkey] = parts.as_slice() else {
                    return Err(Error::malformed("space.listRecords", "invalid space uri"));
                };
                if *did != expected_did {
                    return Err(Error::Protocol(format!(
                        "space.listRecords returned record for {did} instead of {expected_did}"
                    )));
                }
                validate_nsid(coll)?;
                validate_rkey(rkey)?;
                return Ok(((*coll).to_owned(), (*rkey).to_owned()));
            }
            return Err(Error::malformed(
                "space.listRecords",
                "unsupported record uri without collection/rkey",
            ));
        }
    }

    explicit
        .ok_or_else(|| Error::malformed("space.listRecords", "record missing collection and rkey"))
}

fn parse_space_ref(
    raw: &str,
    expected_type: &str,
    allow_insecure_local: bool,
) -> Result<Option<ParsedSpaceRef>> {
    let rest = raw
        .strip_prefix("at:space/")
        .ok_or_else(|| Error::malformed("space ref", format!("invalid space ref: {raw}")))?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [authority, space_type, skey] = parts.as_slice() else {
        return Err(Error::malformed(
            "space ref",
            format!("invalid space ref: {raw}"),
        ));
    };
    identity::validate_did(authority, allow_insecure_local)?;
    validate_nsid(space_type)?;
    validate_skey(skey)?;
    if *space_type != expected_type {
        return Ok(None);
    }
    if expected_type == nsid::VAULT_SPACE {
        VaultRef::parse(raw)?;
    }
    Ok(Some(ParsedSpaceRef {
        raw: raw.to_owned(),
        authority: (*authority).to_owned(),
    }))
}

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

    async fn query_with_space_credential(
        &self,
        space: &str,
        authority: &str,
        host: &str,
        audience: &str,
        nsid: &str,
        params: &[(&str, &str)],
    ) -> Result<Value> {
        for attempt in 0..2 {
            let cred = self
                .credentials
                .space_credential(&self.session, self.resolver.as_ref(), space, authority)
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
                    self.credentials.invalidate_space(space).await;
                }
                Err(e) => return Err(e),
            }
        }
        Err(Error::NotAuthorized("space credential rejected".into()))
    }

    /// Downloads a blob from another member's repo in `vault`, authorized by a
    /// space credential, which is renewed once if their server refuses it.
    async fn space_blob_with_credential(
        &self,
        vault: &VaultRef,
        repo: &str,
        params: &[(&str, &str)],
    ) -> Result<Vec<u8>> {
        let pds = self.resolver.pds_endpoint(repo).await?;
        let mut renewed = false;
        loop {
            let cred = self
                .credentials
                .credential(&self.session, self.resolver.as_ref(), vault)
                .await?;
            let headers = self.credentials.headers(&cred, repo)?;
            let res = self
                .session
                .xrpc()
                .get_bytes(
                    &pds,
                    "com.atproto.space.getBlob",
                    params,
                    headers,
                    MAX_BLOB_BYTES,
                )
                .await;
            match res {
                Err(
                    Error::NotAuthorized(_)
                    | Error::Port {
                        port: "session-expired",
                        ..
                    },
                ) if !renewed => {
                    renewed = true;
                    self.credentials.invalidate(vault).await;
                }
                other => return other,
            }
        }
    }

    /// Lists a repo's records in a space, authenticated either by the
    /// session (own repo) or by a space credential (anyone else's).
    async fn list_space_records(
        &self,
        authority: Option<&str>,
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
                let authority = authority.ok_or_else(|| {
                    Error::Protocol("space credential requested without the space's host".into())
                })?;
                self.query_with_space_credential(
                    space,
                    authority,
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
                    vault.as_str(),
                    vault.authority(),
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

    // Include the checkpoint commit itself so a truncated operation log
    // cannot silently discard changes. Fall back to the normal listing on
    // missing checkpoints, unsupported hosts or inconsistent pagination.
    async fn own_delta(
        &self,
        vault: &VaultRef,
        base: &SyncCursor,
        head: &str,
    ) -> Option<RepoDelta> {
        let repo = self.session.did();
        let start = base.rev.as_deref()?;
        if base.vault != *vault || base.repo_did != repo || start >= head {
            return None;
        }
        let since = preceding_tid(start)?;
        let mut page = String::new();
        let mut seen = HashSet::new();
        let mut ops = SpaceOps::default();
        for _ in 0..MAX_PAGES {
            let mut params = vec![
                ("space", vault.as_str()),
                ("repo", repo),
                ("since", &since),
                ("limit", "1000"),
            ];
            if !page.is_empty() {
                params.push(("cursor", &page));
            }
            let res = self
                .session
                .query("com.atproto.space.listRepoOps", &params)
                .await
                .ok()?;
            let commit = &res["commit"];
            if commit["space"] != vault.as_str() || commit["repo"] != repo || commit["rev"] != head
            {
                return None;
            }
            ops.extend(res["ops"].as_array()?, start, head)?;
            match res.get("cursor") {
                None | Some(Value::Null) => return ops.finish(base, head),
                Some(Value::String(c)) if !c.is_empty() && seen.insert(c.clone()) => {
                    page.clone_from(c);
                }
                _ => return None,
            }
        }
        None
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
            .list_space_records(
                Some(vault.authority()),
                vault.as_str(),
                &did,
                use_credential && !own,
            )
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
        identity::resolve_handle_for_directory(
            self.session.xrpc(),
            self.resolver.as_ref(),
            Some(self.session.pds()),
            handle,
            "https://cloudflare-dns.com/dns-query",
        )
        .await
    }

    async fn identity_records(&self, did: &str) -> Result<Vec<RawRecord>> {
        identity::validate_did(did, self.session.xrpc().allow_insecure_local())?;
        let space = dern_core::identity::space_for(did);
        let own = did == self.session.did();
        self.list_space_records(Some(did), &space, did, !own).await
    }
}

impl AtprotoNetwork {
    fn identity_space(&self) -> String {
        dern_core::identity::space_for(self.session.did())
    }

    async fn identity_members(&self, members: Vec<Value>) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.memberspace.putMembers",
                &json!({ "space": self.identity_space(), "members": members }),
            )
            .await
            .map(|_| ())
    }
}

#[async_trait]
impl Publisher for AtprotoNetwork {
    fn did(&self) -> &str {
        self.session.did()
    }

    async fn create_identity_space(&self) -> Result<()> {
        let body = json!({
            "spaceType": nsid::IDENTITY_SPACE,
            "skey": dern_core::identity::IDENTITY_SKEY,
            "policy": { "$type": "com.atproto.memberspace.policy" },
        });
        match self
            .session
            .procedure("com.atproto.space.createSpace", &body)
            .await
        {
            Ok(_)
            | Err(Error::Port {
                port: "conflict", ..
            }) => Ok(()),
            Err(Error::Protocol(detail)) if detail.contains("SpaceAlreadyExists") => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn put_identity_record(&self, record: &RawRecord) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.space.putRecord",
                &json!({
                    "space": self.identity_space(),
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

    async fn create_identity_record(&self, record: &RawRecord) -> Result<()> {
        // createRecord, unlike putRecord, never replaces an existing record.
        // A taken key comes back as a `conflict` port error.
        self.session
            .procedure(
                "com.atproto.space.createRecord",
                &json!({
                    "space": self.identity_space(),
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

    async fn delete_identity_record(&self, collection: &str, rkey: &str) -> Result<()> {
        self.delete_space_record(&self.identity_space(), collection, rkey)
            .await
            .map(|_| ())
    }

    async fn identity_readers(&self) -> Result<BTreeSet<String>> {
        let space = self.identity_space();
        let mut out = BTreeSet::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        for _ in 0..MAX_PAGES {
            let mut params = vec![("space", space.as_str()), ("limit", "1000")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = self
                .session
                .query("com.atproto.memberspace.listMembers", &params)
                .await?;
            let members = res["members"]
                .as_array()
                .ok_or_else(|| Error::malformed("memberspace.listMembers", "missing members"))?;
            for m in members {
                if out.len() >= MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "memberspace.listMembers: exceeded {MAX_RECORDS} members"
                    )));
                }
                if let Some(did) = m["did"].as_str()
                    && m["read"].as_bool() == Some(true)
                {
                    out.insert(did.to_owned());
                }
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() && !members.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(
                            "memberspace.listMembers: pagination cursor cycle detected".into(),
                        ));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => return Ok(out),
            }
        }
        Err(Error::Protocol(format!(
            "memberspace.listMembers: pagination exceeded {MAX_PAGES} pages"
        )))
    }

    async fn grant_identity_readers(&self, dids: &BTreeSet<String>) -> Result<()> {
        let members: Vec<Value> = dids
            .iter()
            .filter(|d| d.as_str() != self.session.did())
            .map(|did| json!({ "did": did, "read": true, "write": false }))
            .collect();
        if members.is_empty() {
            return Ok(());
        }
        self.identity_members(members).await
    }

    async fn revoke_identity_readers(&self, dids: &BTreeSet<String>) -> Result<()> {
        if dids.is_empty() {
            return Ok(());
        }
        self.session
            .procedure(
                "com.atproto.memberspace.removeMembers",
                &json!({ "space": self.identity_space(), "dids": dids }),
            )
            .await
            .map(|_| ())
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

    async fn put_record_if_match(
        &self,
        vault: &VaultRef,
        record: &RawRecord,
        precondition: RecordPrecondition<'_>,
    ) -> Result<Option<String>> {
        let mut body = json!({
            "space": vault.as_str(),
            "repo": self.session.did(),
            "collection": record.collection,
            "rkey": record.rkey,
            "record": record.value,
            "validate": false,
        });
        // Spaces putRecord can update an existing path even with a null
        // swapRecord. createRecord enforces nonexistence in the transaction.
        let method = match precondition {
            RecordPrecondition::MustNotExist => "com.atproto.space.createRecord",
            RecordPrecondition::Cid(c) => {
                if record.collection == nsid::PASSKEY_RECOVERY {
                    return Err(Error::Protocol("recovery generations are immutable".into()));
                }
                body["swapRecord"] = json!(c);
                "com.atproto.space.putRecord"
            }
        };
        let res = self.session.procedure(method, &body).await?;
        Ok(res["cid"].as_str().map(str::to_owned))
    }

    async fn create_records(&self, vault: &VaultRef, records: &[RawRecord]) -> Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        if records.len() > MAX_BATCH_WRITES {
            return Err(Error::Protocol(format!(
                "a batch may hold at most {MAX_BATCH_WRITES} writes"
            )));
        }
        // The host applies the writes in one transaction, and a create of a
        // key that is taken fails them all with `RecordAlreadyExists`.
        let writes: Vec<Value> = records
            .iter()
            .map(|r| {
                json!({
                    "$type": "com.atproto.space.applyWrites#create",
                    "collection": r.collection,
                    "rkey": r.rkey,
                    "value": r.value,
                })
            })
            .collect();
        self.session
            .procedure(
                "com.atproto.space.applyWrites",
                &json!({
                    "space": vault.as_str(),
                    "repo": self.session.did(),
                    "validate": false,
                    "writes": writes,
                }),
            )
            .await
            .map(|_| ())
    }

    async fn delete_record(&self, vault: &VaultRef, collection: &str, rkey: &str) -> Result<()> {
        match self
            .session
            .procedure(
                "com.atproto.space.deleteRecord",
                &json!({
                    "space": vault.as_str(),
                    "repo": self.session.did(),
                    "collection": collection,
                    "rkey": rkey,
                }),
            )
            .await
        {
            Ok(_) | Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }

    async fn upload_blob(&self, _vault: &VaultRef, data: &[u8]) -> Result<UploadedBlob> {
        if data.len() > MAX_BLOB_BYTES {
            return Err(Error::Protocol(format!(
                "blob exceeds maximum upload size of {MAX_BLOB_BYTES} bytes"
            )));
        }
        let digest = sha256(data);
        let res = self.session.upload_blob(data).await?;
        let blob = res
            .get("blob")
            .filter(|v| !v.is_null())
            .cloned()
            .ok_or_else(|| Error::malformed("uploadBlob", "missing blob object"))?;
        let cid = blob["ref"]["$link"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Error::malformed("uploadBlob", "missing blob ref.$link CID"))?
            .to_owned();
        if let Some(reported) = blob["size"].as_u64()
            && reported != data.len() as u64
        {
            return Err(Error::Protocol(format!(
                "uploadBlob reported size {reported} != {}",
                data.len()
            )));
        }
        Ok(UploadedBlob {
            cid,
            blob_ref: Some(blob),
            size_bytes: data.len() as u64,
            sha256: digest,
        })
    }

    async fn get_blob(
        &self,
        vault: &VaultRef,
        repo_did: &str,
        cid: &str,
        expected_sha256: Option<[u8; 32]>,
    ) -> Result<Vec<u8>> {
        identity::validate_did(repo_did, self.session.xrpc().allow_insecure_local())?;
        if cid.is_empty()
            || cid.len() > 256
            || cid.contains("..")
            || cid
                .bytes()
                .any(|b| b.is_ascii_control() || matches!(b, b'/' | b'\\' | b'?' | b'#' | b' '))
        {
            return Err(Error::malformed("blob cid", "invalid CID"));
        }
        // Blobs written into a space are served only by the space endpoint:
        // `com.atproto.sync.getBlob` knows public repos and answers
        // `BlobNotFound` for them.
        let params = [("space", vault.as_str()), ("repo", repo_did), ("cid", cid)];
        let bytes = if repo_did == self.session.did() {
            self.session
                .get_bytes("com.atproto.space.getBlob", &params, MAX_BLOB_BYTES)
                .await?
        } else {
            self.space_blob_with_credential(vault, repo_did, &params)
                .await?
        };
        if bytes.len() > MAX_BLOB_BYTES {
            return Err(Error::Protocol(format!(
                "blob exceeds maximum download size of {MAX_BLOB_BYTES} bytes"
            )));
        }
        if let Some(expected) = expected_sha256
            && sha256(&bytes) != expected
        {
            return Err(Error::Decrypt("blob sha256 mismatch"));
        }
        Ok(bytes)
    }

    async fn space_writers(&self, vault: &VaultRef) -> Result<BTreeMap<String, Option<String>>> {
        let me = self.session.did().to_owned();
        let personal = self.is_personal_vault(vault).await;
        let mut writers = if personal {
            BTreeMap::new()
        } else {
            self.writers(vault).await?
        };
        let own = self.own_rev(vault).await;
        writers.insert(me, own);
        Ok(writers)
    }

    async fn list_space_records_since(
        &self,
        vault: &VaultRef,
        repo_did: &str,
        remote_rev: Option<&str>,
        cursor: Option<&SyncCursor>,
    ) -> Result<RepoDelta> {
        let own = repo_did == self.session.did();
        let personal = self.is_personal_vault(vault).await;
        let rev = remote_rev.map(str::to_owned);
        // Credential-authenticated remote ops require a commit MAC. Only
        // use the session endpoint for our own repo, never for other writers.
        if own
            && let (Some(base), Some(head)) = (cursor, remote_rev)
            && let Some(delta) = self.own_delta(vault, base, head).await
        {
            return Ok(delta);
        }
        let records = match self
            .list_space_records(
                Some(vault.authority()),
                vault.as_str(),
                repo_did,
                !personal && !own,
            )
            .await
        {
            Err(Error::NotFound(_)) if own => vec![],
            other => other?,
        };
        let mut last_rkeys = BTreeMap::new();
        for rec in &records {
            let replace = last_rkeys
                .get(&rec.collection)
                .is_none_or(|cur: &String| rec.rkey > *cur);
            if replace {
                last_rkeys.insert(rec.collection.clone(), rec.rkey.clone());
            }
        }
        let next_cursor = SyncCursor {
            vault: vault.clone(),
            repo_did: repo_did.to_owned(),
            rev: rev.clone(),
            last_rkeys,
            updated_at: 0,
        };
        Ok(RepoDelta::Full {
            records,
            rev,
            cursor: next_cursor,
        })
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

/// The introduction mailbox `host` runs for `session`
/// ([`dern_core::introduction::session_id`], 32 hex digits).
fn introduction_space(host: &str, session: &str) -> Result<String> {
    if session.len() != 32 || !session.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::malformed(
            "introduction session",
            "expected 32 hex digits",
        ));
    }
    if !host.starts_with("did:") || host.contains('/') || host.bytes().any(|b| b.is_ascii_control())
    {
        return Err(Error::malformed("introduction host", "expected a DID"));
    }
    Ok(format!(
        "at:space/{host}/{}/{session}",
        nsid::INTRODUCTION_SPACE
    ))
}

#[async_trait]
impl IntroductionMailbox for AtprotoNetwork {
    async fn open_introduction(&self, guest: &str, session: &str) -> Result<()> {
        let space = introduction_space(self.session.did(), session)?;
        let body = json!({
            "spaceType": nsid::INTRODUCTION_SPACE,
            "skey": session,
            "policy": { "$type": "com.atproto.memberspace.policy" },
        });
        match self
            .session
            .procedure("com.atproto.space.createSpace", &body)
            .await
        {
            Ok(_)
            | Err(Error::Port {
                port: "conflict", ..
            }) => {}
            Err(Error::Protocol(detail)) if detail.contains("SpaceAlreadyExists") => {}
            Err(e) => return Err(e),
        }
        self.session
            .procedure(
                "com.atproto.memberspace.putMembers",
                &json!({
                    "space": space,
                    "members": [{ "did": guest, "read": true, "write": true }],
                }),
            )
            .await
            .map(|_| ())
    }

    async fn post_introduction(
        &self,
        host: &str,
        session: &str,
        post: &IntroductionPost,
    ) -> Result<()> {
        let space = introduction_space(host, session)?;
        let mut record =
            serde_json::to_value(post).map_err(|e| Error::malformed("introduction message", e))?;
        record["$type"] = json!(nsid::INTRODUCTION_MESSAGE);
        self.session
            .procedure(
                "com.atproto.space.putRecord",
                &json!({
                    "space": space,
                    "repo": self.session.did(),
                    "collection": nsid::INTRODUCTION_MESSAGE,
                    "rkey": post.rkey(),
                    "record": record,
                    "validate": false,
                }),
            )
            .await
            .map(|_| ())
    }

    async fn introduction_posts(
        &self,
        host: &str,
        guest: &str,
        session: &str,
    ) -> Result<Vec<IntroductionPost>> {
        let space = introduction_space(host, session)?;
        let me = self.session.did();
        let mut out = Vec::new();
        // Each side's posts sit in its own repo in the space, and a post
        // counts only from the repo of the role it claims.
        for (repo, role) in [
            (host, IntroductionRole::Host),
            (guest, IntroductionRole::Guest),
        ] {
            let records = self
                .list_space_records(Some(host), &space, repo, repo != me)
                .await?;
            out.extend(
                records
                    .into_iter()
                    .filter(|r| r.collection == nsid::INTRODUCTION_MESSAGE)
                    .filter_map(|r| {
                        let post: IntroductionPost = serde_json::from_value(r.value).ok()?;
                        (post.from == role && r.rkey == post.rkey()).then_some(post)
                    }),
            );
        }
        Ok(out)
    }

    async fn close_introduction(&self, host: &str, session: &str) -> Result<()> {
        let space = introduction_space(host, session)?;
        let me = self.session.did();
        let result = if host == me {
            self.session
                .procedure("com.atproto.space.deleteSpace", &json!({ "space": space }))
                .await
                .map(|_| ())
        } else {
            let mut last = Ok(());
            for rkey in ["guest-0", "guest-r"] {
                let r = self
                    .session
                    .procedure(
                        "com.atproto.space.deleteRecord",
                        &json!({
                            "space": space,
                            "repo": me,
                            "collection": nsid::INTRODUCTION_MESSAGE,
                            "rkey": rkey,
                        }),
                    )
                    .await;
                if let Err(e) = r
                    && !matches!(e, Error::NotFound(_))
                {
                    last = Err(e);
                }
            }
            last
        };
        match result {
            Ok(()) | Err(Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e),
        }
    }
}

impl AtprotoNetwork {
    /// Publishes an append-only, ML-DSA-65 signed [`AuditEntry`] to `vault`
    /// (`academy.rawkode.dern.audit`) with an optimistic non-existence check.
    pub async fn publish_audit_entry(&self, vault: &VaultRef, entry: &AuditEntry) -> Result<()> {
        VaultTransport::put_audit_entry(self, vault, entry).await
    }

    /// Fetches all audit log entries (`academy.rawkode.dern.audit`) from
    /// writers of `vault`, validating repo ownership and rkey matching before
    /// returning them sorted by sequence number. Callers must still verify the
    /// chain with [`dern_core::audit_log::AuditChain::verify`].
    pub async fn fetch_audit_entries(&self, vault: &VaultRef) -> Result<Vec<AuditEntry>> {
        let snap = self.snapshot(vault, None).await?;
        let mut entries = Vec::new();
        for repo in snap.repos {
            for raw in repo.records {
                if raw.collection == nsid::AUDIT_LOG {
                    let entry: AuditEntry = raw.parse()?;
                    if entry.actor.did != repo.did {
                        return Err(Error::Protocol(format!(
                            "audit entry seq {} stored outside actor repo {}",
                            entry.seq, repo.did
                        )));
                    }
                    if raw.rkey != AuditEntry::rkey_for(entry.seq) {
                        return Err(Error::Protocol(format!(
                            "audit entry rkey {} does not match seq {}",
                            raw.rkey, entry.seq
                        )));
                    }
                    entries.push(entry);
                }
            }
        }
        entries.sort_by_key(|e| e.seq);
        Ok(entries)
    }

    /// Publishes a sealed Shamir [`RecoveryShareRecord`] into `vault`.
    pub async fn publish_recovery_share(
        &self,
        vault: &VaultRef,
        record: &RecoveryShareRecord,
    ) -> Result<()> {
        VaultTransport::put_recovery_share(self, vault, record).await
    }

    /// Lists all [`RecoveryShareRecord`] entries in `vault`. Callers must
    /// verify and decrypt each share via [`dern_core::shamir::open_recovery_share`].
    pub async fn fetch_recovery_shares(
        &self,
        vault: &VaultRef,
    ) -> Result<Vec<(String, RecoveryShareRecord)>> {
        VaultTransport::list_recovery_shares(self, vault).await
    }

    async fn list_own_public_rkeys(&self, collection: &str) -> Result<Vec<String>> {
        validate_nsid(collection)?;
        let me = self.session.did();
        let mut out = Vec::new();
        let mut seen_rkeys = HashSet::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        let mut total_seen = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "{collection}: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("repo", me), ("collection", collection), ("limit", "100")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = match self
                .session
                .query("com.atproto.repo.listRecords", &params)
                .await
            {
                Ok(v) => v,
                Err(Error::NotFound(_)) if pages == 1 => return Ok(out),
                Err(e) => return Err(e),
            };
            let records = res["records"]
                .as_array()
                .ok_or_else(|| Error::malformed("listRecords", "missing records array"))?;
            for rec in records {
                total_seen += 1;
                if total_seen > MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "{collection}: pagination exceeded {MAX_RECORDS} records"
                    )));
                }
                let rkey = extract_public_rkey(rec, me, collection)?;
                if seen_rkeys.insert(rkey.clone()) {
                    out.push(rkey);
                }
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

    async fn list_spaces_by_type(
        &self,
        space_type: &str,
        space_did: Option<&str>,
    ) -> Result<Vec<ParsedSpaceRef>> {
        validate_nsid(space_type)?;
        let allow_local = self.session.xrpc().allow_insecure_local();
        if let Some(did) = space_did {
            identity::validate_did(did, allow_local)?;
        }
        let mut out = Vec::new();
        let mut seen_spaces = HashSet::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        let mut total_seen = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "space.listSpaces: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("spaceType", space_type), ("limit", "100")];
            if let Some(did) = space_did {
                params.push(("spaceDid", did));
            }
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = match self
                .session
                .query("com.atproto.space.listSpaces", &params)
                .await
            {
                Ok(v) => v,
                Err(Error::NotFound(_)) if pages == 1 => return Ok(out),
                Err(e) => return Err(e),
            };
            let spaces = res["spaces"]
                .as_array()
                .ok_or_else(|| Error::malformed("space.listSpaces", "missing spaces array"))?;
            for s in spaces {
                total_seen += 1;
                if total_seen > MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "space.listSpaces: pagination exceeded {MAX_RECORDS} records"
                    )));
                }
                let raw = s["space"].as_str().ok_or_else(|| {
                    Error::malformed("space.listSpaces", "space entry missing string space field")
                })?;
                if let Some(parsed) = parse_space_ref(raw, space_type, allow_local)?
                    && seen_spaces.insert(parsed.raw.clone())
                {
                    out.push(parsed);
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

    async fn list_own_space_record_refs(
        &self,
        space: &str,
        allow_space_not_found: bool,
    ) -> Result<Option<Vec<(String, String)>>> {
        let me = self.session.did();
        let mut out = Vec::new();
        let mut seen_refs = HashSet::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        let mut pages = 0usize;
        let mut total_seen = 0usize;
        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(Error::Protocol(format!(
                    "space.listRecords: pagination exceeded {MAX_PAGES} pages"
                )));
            }
            let mut params = vec![("space", space), ("repo", me), ("limit", "1000")];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = match self
                .session
                .query("com.atproto.space.listRecords", &params)
                .await
            {
                Ok(v) => v,
                Err(Error::NotFound(_)) if pages == 1 => {
                    return Ok(if allow_space_not_found {
                        None
                    } else {
                        Some(out)
                    });
                }
                Err(e) => return Err(e),
            };
            let records = res["records"]
                .as_array()
                .ok_or_else(|| Error::malformed("space.listRecords", "missing records array"))?;
            for rec in records {
                total_seen += 1;
                if total_seen > MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "space.listRecords: pagination exceeded {MAX_RECORDS} records"
                    )));
                }
                let pair = extract_space_record_ref(rec, me)?;
                if !is_dern_space_collection(&pair.0) {
                    continue;
                }
                if seen_refs.insert(pair.clone()) {
                    out.push(pair);
                }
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
                _ => return Ok(Some(out)),
            }
        }
    }

    async fn collect_purge_inventory(&self) -> Result<PurgeInventory> {
        let me = self.session.did().to_owned();
        let allow_local = self.session.xrpc().allow_insecure_local();

        let mut public_records = BTreeMap::new();
        for collection in PUBLIC_DERN_COLLECTIONS {
            let rkeys = self.list_own_public_rkeys(collection).await?;
            if !rkeys.is_empty() {
                public_records.insert(collection.to_owned(), rkeys);
            }
        }

        let mut owned_vault_spaces = BTreeMap::new();
        let mut shared_spaces = BTreeMap::new();
        let mut seen_vaults = HashSet::new();
        let vault_spaces = match self.list_spaces_by_type(nsid::VAULT_SPACE, None).await {
            Ok(spaces) => spaces,
            Err(Error::NotAuthorized(_)) => {
                self.list_spaces_by_type(nsid::VAULT_SPACE, Some(&me))
                    .await?
            }
            Err(e) => return Err(e),
        };
        for space in vault_spaces {
            if !seen_vaults.insert(space.raw.clone()) {
                continue;
            }
            let records = self
                .list_own_space_record_refs(&space.raw, false)
                .await?
                .unwrap_or_default();
            if space.authority == me {
                owned_vault_spaces.insert(space.raw, records);
            } else {
                shared_spaces.insert(space.raw, records);
            }
        }

        let personal_raw = format!("at:space/{me}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let _ = parse_space_ref(&personal_raw, nsid::VAULT_SPACE, allow_local)?;
        if !seen_vaults.contains(&personal_raw)
            && let Some(records) = self.list_own_space_record_refs(&personal_raw, true).await?
            && !records.is_empty()
        {
            owned_vault_spaces.insert(personal_raw, records);
        }

        let mut pairing_spaces = BTreeMap::new();
        for space in self
            .list_spaces_by_type(nsid::PAIRING_SPACE, Some(&me))
            .await?
        {
            let records = self
                .list_own_space_record_refs(&space.raw, false)
                .await?
                .unwrap_or_default();
            if space.authority == me {
                pairing_spaces.insert(space.raw, records);
            } else {
                shared_spaces.insert(space.raw, records);
            }
        }

        // A PDS can answer an empty list for a space that does not exist, so
        // an empty identity space counts only when the PDS lists it.
        let identity_raw = dern_core::identity::space_for(&me);
        let listed = self
            .list_spaces_by_type(nsid::IDENTITY_SPACE, Some(&me))
            .await?
            .iter()
            .any(|space| space.raw == identity_raw);
        let identity_space = self
            .list_own_space_record_refs(&identity_raw, true)
            .await?
            .filter(|records| listed || !records.is_empty())
            .map(|records| (identity_raw, records));

        Ok(PurgeInventory {
            did: me,
            public_records,
            owned_vault_spaces,
            pairing_spaces,
            shared_spaces,
            identity_space,
        })
    }

    async fn delete_public_record(&self, collection: &str, rkey: &str) -> Result<bool> {
        validate_nsid(collection)?;
        validate_rkey(rkey)?;
        match self
            .session
            .procedure(
                "com.atproto.repo.deleteRecord",
                &json!({
                    "repo": self.session.did(),
                    "collection": collection,
                    "rkey": rkey,
                }),
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    async fn delete_space_record(&self, space: &str, collection: &str, rkey: &str) -> Result<bool> {
        validate_nsid(collection)?;
        validate_rkey(rkey)?;
        match self
            .session
            .procedure(
                "com.atproto.space.deleteRecord",
                &json!({
                    "space": space,
                    "repo": self.session.did(),
                    "collection": collection,
                    "rkey": rkey,
                }),
            )
            .await
        {
            Ok(_) => Ok(true),
            Err(Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    async fn delete_space_idempotent(&self, space: &str) -> Result<bool> {
        match self
            .session
            .procedure("com.atproto.space.deleteSpace", &json!({ "space": space }))
            .await
        {
            Ok(_) => Ok(true),
            Err(Error::NotFound(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Inventories all Dern public repo records, owned vault spaces, pairing
    /// spaces, and own records inside shared vault spaces on the signed-in
    /// account's PDS without modifying or deleting anything.
    pub async fn plan_purge_pds(&self) -> Result<PdsPurgePlan> {
        let inv = self.collect_purge_inventory().await?;
        let public_records = inv
            .public_records
            .iter()
            .map(|(collection, rkeys)| (collection.clone(), rkeys.len()))
            .collect();
        let owned_vault_spaces = inv.owned_vault_spaces.keys().cloned().collect();
        let pairing_spaces = inv.pairing_spaces.keys().cloned().collect();
        let shared_vault_spaces = inv.shared_spaces.keys().cloned().collect();
        let own_space_record_count = inv
            .owned_vault_spaces
            .values()
            .chain(inv.pairing_spaces.values())
            .chain(inv.shared_spaces.values())
            .chain(inv.identity_space.iter().map(|(_, records)| records))
            .map(Vec::len)
            .sum();
        Ok(PdsPurgePlan {
            did: inv.did,
            public_records,
            owned_vault_spaces,
            pairing_spaces,
            shared_vault_spaces,
            identity_space: inv.identity_space.map(|(space, _)| space),
            own_space_record_count,
        })
    }

    /// Deletes all Dern public repo records, own space records, owned vault
    /// spaces, and owned pairing spaces for the signed-in account on its PDS.
    ///
    /// Shared spaces whose authority is another DID are never deleted: only the
    /// signed-in account's own records inside those spaces are deleted, and the
    /// space reference is reported in [`PdsPurgeReport::skipped_shared_spaces`].
    pub async fn purge_all_dern_records(&self) -> Result<PdsPurgeReport> {
        let inv = self.collect_purge_inventory().await?;
        let mut report = PdsPurgeReport {
            did: inv.did,
            ..Default::default()
        };

        for (collection, rkeys) in &inv.public_records {
            for rkey in rkeys {
                if self.delete_public_record(collection, rkey).await? {
                    report.deleted_public_records += 1;
                }
            }
        }

        for (space, records) in &inv.owned_vault_spaces {
            for (collection, rkey) in records {
                match self.delete_space_record(space, collection, rkey).await {
                    Ok(true) => report.deleted_space_records += 1,
                    Ok(false) | Err(Error::NotAuthorized(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            if self.delete_space_idempotent(space).await? {
                report.deleted_vault_spaces.push(space.clone());
            }
            if let Ok(vault) = VaultRef::parse(space) {
                self.policies.lock().await.remove(&vault);
                self.credentials.invalidate(&vault).await;
            }
        }

        for (space, records) in &inv.shared_spaces {
            for (collection, rkey) in records {
                if self.delete_space_record(space, collection, rkey).await? {
                    report.deleted_space_records += 1;
                }
            }
            report.skipped_shared_spaces.push(space.clone());
            if let Ok(vault) = VaultRef::parse(space) {
                self.policies.lock().await.remove(&vault);
                self.credentials.invalidate(&vault).await;
            }
        }

        for (space, records) in &inv.pairing_spaces {
            for (collection, rkey) in records {
                match self.delete_space_record(space, collection, rkey).await {
                    Ok(true) => report.deleted_space_records += 1,
                    Ok(false) | Err(Error::NotAuthorized(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            if self.delete_space_idempotent(space).await? {
                report.deleted_pairing_spaces.push(space.clone());
            }
        }

        // Last, so a purge that stops part way leaves an account that still
        // verifies.
        if let Some((space, records)) = &inv.identity_space {
            for (collection, rkey) in records {
                match self.delete_space_record(space, collection, rkey).await {
                    Ok(true) => report.deleted_space_records += 1,
                    Ok(false) | Err(Error::NotAuthorized(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            if self.delete_space_idempotent(space).await? {
                report.deleted_identity_space = Some(space.clone());
            }
        }

        Ok(report)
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
    async fn recovery_uses_create_only_space_writes() {
        let (net, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({"did": DID_A, "accessJwt":"at", "refreshJwt":"rt"}).to_string(),
                )
            } else if req.contains("com.atproto.space.createRecord") && req.contains("example.2") {
                (200, json!({"cid":"created"}).to_string())
            } else {
                (400, "{}".into())
            }
        })
        .await;
        let vault =
            VaultRef::parse(&format!("at:space/{DID_A}/{}/personal", nsid::VAULT_SPACE)).unwrap();
        let rec = RawRecord {
            collection: nsid::PASSKEY_RECOVERY.into(),
            rkey: "example.2".into(),
            value: json!({}),
        };
        assert_eq!(
            net.put_record_if_match(&vault, &rec, RecordPrecondition::MustNotExist)
                .await
                .unwrap()
                .as_deref(),
            Some("created")
        );
        assert!(
            net.put_record_if_match(&vault, &rec, RecordPrecondition::Cid("old"))
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn batches_create_every_record_in_one_apply_writes() {
        let (net, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({"did": DID_A, "accessJwt":"at", "refreshJwt":"rt"}).to_string(),
                )
            } else if req.contains("com.atproto.space.applyWrites") && req.contains("taken.1") {
                (
                    400,
                    json!({"error":"RecordAlreadyExists", "message":"exists"}).to_string(),
                )
            } else if req.contains("com.atproto.space.applyWrites")
                && req.matches("com.atproto.space.applyWrites#create").count() == 2
                && req.contains("a.1")
                && req.contains("b.1")
            {
                (200, json!({"results":[]}).to_string())
            } else {
                (500, "{}".into())
            }
        })
        .await;
        let vault =
            VaultRef::parse(&format!("at:space/{DID_A}/{}/personal", nsid::VAULT_SPACE)).unwrap();
        let rec = |rkey: &str| RawRecord {
            collection: nsid::ITEM.into(),
            rkey: rkey.into(),
            value: json!({}),
        };
        net.create_records(&vault, &[rec("a.1"), rec("b.1")])
            .await
            .unwrap();
        assert!(matches!(
            net.create_records(&vault, &[rec("a.1"), rec("taken.1")])
                .await,
            Err(Error::Port {
                port: "conflict",
                ..
            })
        ));
        let many = vec![rec("a.1"); MAX_BATCH_WRITES + 1];
        assert!(matches!(
            net.create_records(&vault, &many).await,
            Err(Error::Protocol(_))
        ));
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
    async fn identity_records_reads_the_identity_space_and_fails_closed() {
        let (net_cycle, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else if !req.contains("academy.rawkode.dern.identity") {
                (400, json!({ "error": "InvalidRequest" }).to_string())
            } else if req.contains("cursor=c1") {
                (200, json!({ "records": [], "cursor": "c2" }).to_string())
            } else {
                (200, json!({ "records": [], "cursor": "c1" }).to_string())
            }
        })
        .await;
        let err = net_cycle.identity_records(DID_A).await.unwrap_err();
        assert!(err.to_string().contains("cycle"), "{err}");

        // Any failure, a missing space included, is an error: there is no
        // fallback to anything public.
        for (status, error) in [(400, "InvalidRequest"), (400, "SpaceNotFound"), (500, "x")] {
            let (net, _) = mock_session(move |req| {
                if req.contains("createSession") {
                    (
                        200,
                        json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                    )
                } else {
                    (
                        status,
                        json!({ "error": error, "message": "no" }).to_string(),
                    )
                }
            })
            .await;
            assert!(net.identity_records(DID_A).await.is_err());
        }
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

    #[tokio::test]
    async fn another_members_blob_is_read_with_a_renewed_space_credential() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let syncs = Arc::new(AtomicUsize::new(0));
        let writers = Arc::new(AtomicUsize::new(0));
        let (syncs_srv, writers_srv) = (Arc::clone(&syncs), Arc::clone(&writers));
        let (net, _) = mock_session(move |req| {
            if !req.contains("com.atproto.space.getBlob") {
                return mock_space_response(&req, &syncs_srv, &writers_srv);
            }
            let lower = req.to_ascii_lowercase();
            if lower.contains("bearer at")
                || !lower.contains("repo=did%3aplc%3abbbb")
                || !lower.contains(&format!("atproto-space-audience: {DID_B}"))
            {
                return (400, json!({ "error": "RepoNotFound" }).to_string());
            }
            // The first credential is stale; only its replacement works.
            if req.contains(".sig-2") {
                (200, "sealed bytes".into())
            } else {
                (401, json!({ "error": "NotAuthorized" }).to_string())
            }
        })
        .await;
        let shared = VaultRef::parse(&format!(
            "at:space/{DID_A}/{}/team-shared",
            nsid::VAULT_SPACE
        ))
        .unwrap();
        let expected = sha256(b"sealed bytes");
        let blob = net
            .get_blob(&shared, DID_B, "bafkreitestcid123", Some(expected))
            .await
            .unwrap();
        assert_eq!(blob, b"sealed bytes");
        assert_eq!(syncs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn blob_upload_download_sha256_and_cas_conflict_mapping() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let stored_blob = Arc::new(tokio::sync::Mutex::new(Vec::<u8>::new()));
        let stored_srv = Arc::clone(&stored_blob);
        let tamper_download = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tamper_srv = Arc::clone(&tamper_download);

        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let stored = Arc::clone(&stored_srv);
                let tamper = Arc::clone(&tamper_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let head_end = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break buf.len();
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                    let content_len: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < head_end + content_len {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = &buf[head_end..];
                    if head.contains("createSession") {
                        let resp_body = json!({
                            "did": DID_A,
                            "accessJwt": "tok",
                            "refreshJwt": "ref"
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else if head.contains("com.atproto.repo.uploadBlob") {
                        *stored.lock().await = body.to_vec();
                        let resp_body = json!({
                            "blob": {
                                "$type": "blob",
                                "ref": { "$link": "bafkreitestcid123" },
                                "mimeType": "application/octet-stream",
                                "size": body.len(),
                            }
                        })
                        .to_string();
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            resp_body.len(),
                            resp_body
                        );
                        let _ = s.write_all(resp.as_bytes()).await;
                    } else if head.contains("com.atproto.space.getBlob") {
                        let request = head.lines().next().unwrap_or_default();
                        assert!(request.contains("space=at"), "{request}");
                        assert!(request.contains("personal"), "{request}");
                        assert!(request.contains("repo=did"), "{request}");
                        assert!(request.contains("cid=bafkreitestcid123"), "{request}");
                        let mut bytes = stored.lock().await.clone();
                        if tamper.load(std::sync::atomic::Ordering::SeqCst) && !bytes.is_empty() {
                            bytes[0] ^= 0xFF;
                        }
                        let resp_hdr = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                            bytes.len()
                        );
                        let _ = s.write_all(resp_hdr.as_bytes()).await;
                        let _ = s.write_all(&bytes).await;
                    } else if head.contains("com.atproto.space.createRecord") {
                        let req_json: Value = serde_json::from_slice(body).unwrap();
                        if req_json["rkey"] == "conflict-rkey" {
                            let resp_body = json!({
                                "error": "RecordAlreadyExists",
                                "message": "record already exists"
                            })
                            .to_string();
                            let resp = format!(
                                "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                resp_body.len(),
                                resp_body
                            );
                            let _ = s.write_all(resp.as_bytes()).await;
                        } else {
                            let resp_body = json!({ "cid": "bafyputcid" }).to_string();
                            let resp = format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                                resp_body.len(),
                                resp_body
                            );
                            let _ = s.write_all(resp.as_bytes()).await;
                        }
                    } else if head.contains("com.atproto.space.deleteRecord") {
                        let _ = s
                            .write_all(
                                b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                            )
                            .await;
                    } else {
                        let _ = s
                            .write_all(
                                b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                            )
                            .await;
                    }
                });
            }
        });

        let xrpc = Xrpc::new().with_insecure_local(true);
        let session = Session::login(xrpc, &base, "alice.test", "pw")
            .await
            .unwrap();
        let net = AtprotoNetwork::new(session, Arc::new(StaticResolver(base)));
        let vault =
            VaultRef::parse(&format!("at:space/{DID_A}/{}/personal", nsid::VAULT_SPACE)).unwrap();

        let payload = b"encrypted-blob-bytes-1234";
        let up = net.upload_blob(&vault, payload).await.unwrap();
        assert_eq!(up.cid, "bafkreitestcid123");
        assert_eq!(up.sha256, sha256(payload));

        let dl = net
            .get_blob(&vault, DID_A, &up.cid, Some(up.sha256))
            .await
            .unwrap();
        assert_eq!(dl, payload);

        // Tampered download fails SHA-256 verification.
        tamper_download.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(
            net.get_blob(&vault, DID_A, &up.cid, Some(up.sha256)).await,
            Err(Error::Decrypt("blob sha256 mismatch"))
        ));

        // RecordAlreadyExists maps to Error::Port { port: "conflict", .. }.
        let conflict_rec = RawRecord {
            collection: nsid::ITEM.into(),
            rkey: "conflict-rkey".into(),
            value: json!({}),
        };
        assert!(matches!(
            net.put_record_if_match(&vault, &conflict_rec, RecordPrecondition::MustNotExist)
                .await,
            Err(Error::Port {
                port: "conflict",
                ..
            })
        ));
        net.delete_record(&vault, nsid::ITEM, "conflict-rkey")
            .await
            .unwrap();
    }

    async fn spawn_audit_mock_server() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let records: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let records_srv = Arc::clone(&records);

        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let records = Arc::clone(&records_srv);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let head_end = loop {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break buf.len();
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
                    let content_len: usize = head
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    while buf.len() < head_end + content_len {
                        let n = s.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = &buf[head_end..];
                    let resp_body = if head.contains("createSession") {
                        json!({ "did": DID_A, "accessJwt": "tok", "refreshJwt": "ref" })
                    } else if head.contains("com.atproto.space.createRecord") || head.contains("com.atproto.space.putRecord") {
                        let req: Value = serde_json::from_slice(body).unwrap();
                        if req["collection"] == nsid::AUDIT_LOG {
                            assert!(head.contains("com.atproto.space.createRecord"));
                            assert!(req.get("swapRecord").is_none());
                        }
                        records.lock().await.push(json!({
                            "collection": req["collection"],
                            "rkey": req["rkey"],
                            "value": req["record"]
                        }));
                        json!({ "cid": "bafyauditcid" })
                    } else if head.contains("com.atproto.space.listRepoOps") {
                        assert!(head.contains("since=3aaaaaaaaaa22"));
                        let commit = json!({"space":format!("at:space/{DID_A}/{}/personal",nsid::VAULT_SPACE),
                            "repo":DID_A,"rev":"3aaaaaaaaaa25"});
                        if head.contains("cursor=next") {
                            json!({"commit":commit,"ops":[{"rev":"3aaaaaaaaaa25","collection":nsid::ITEM,"rkey":"gone","cid":null}]})
                        } else {
                            json!({"commit":commit,"cursor":"next","ops":[{"rev":"3aaaaaaaaaa23"},
                                {"rev":"3aaaaaaaaaa24","collection":nsid::ITEM,"rkey":"new","cid":"new","value":{"version":1}}]})
                        }
                    } else if head.contains("com.atproto.space.listRecords") {
                        json!({ "records": *records.lock().await })
                    } else if head.contains("com.atproto.space.getLatestCommit") {
                        json!({ "commit": { "rev": "rev-1" } })
                    } else if head.contains("com.atproto.space.getRepo") {
                        json!({ "did": DID_A, "rev": "rev-1" })
                    } else {
                        json!({})
                    }
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        base
    }

    #[tokio::test]
    async fn pds_delta_pages_resume_from_verified_revision() {
        let base = spawn_audit_mock_server().await;
        let vault =
            VaultRef::parse(&format!("at:space/{DID_A}/{}/personal", nsid::VAULT_SPACE)).unwrap();
        let session = Session::login(
            Xrpc::new().with_insecure_local(true),
            &base,
            "alice.test",
            "pw",
        )
        .await
        .unwrap();
        let net = AtprotoNetwork::new(session, Arc::new(StaticResolver(base)));
        let cursor = SyncCursor {
            vault: vault.clone(),
            repo_did: DID_A.into(),
            rev: Some("3aaaaaaaaaa23".into()),
            last_rkeys: BTreeMap::new(),
            updated_at: 0,
        };
        let delta = net
            .list_space_records_since(&vault, DID_A, Some("3aaaaaaaaaa25"), Some(&cursor))
            .await
            .unwrap();
        let RepoDelta::Incremental {
            upserted, deleted, ..
        } = delta
        else {
            panic!("expected delta")
        };
        assert_eq!(upserted[0].rkey, "new");
        assert_eq!(deleted[0].1, "gone");
        let fallback = net
            .list_space_records_since(&vault, DID_A, Some("3aaaaaaaaaa26"), Some(&cursor))
            .await
            .unwrap();
        assert!(matches!(fallback, RepoDelta::Full { .. }));
    }

    #[tokio::test]
    async fn publish_and_fetch_audit_entries_round_trip() {
        use dern_core::audit_log::{AuditAction, AuditChain};
        use dern_core::keys::{AccountKeys, DeviceKeys};
        use dern_core::records::AuthorRef;
        use dern_core::shamir::{SealRecoveryShare, seal_recovery_share, split_secret};

        let base = spawn_audit_mock_server().await;
        let vault_str = format!("at:space/{DID_A}/{}/personal", nsid::VAULT_SPACE);
        let xrpc = Xrpc::new().with_insecure_local(true);
        let session = Session::login(xrpc, &base, "alice.test", "pw")
            .await
            .unwrap();
        let net = AtprotoNetwork::new(session, Arc::new(StaticResolver(base)));
        let vault = VaultRef::parse(&vault_str).unwrap();

        let dev = DeviceKeys::generate();
        let dev_id = dev.id();
        let author = AuthorRef {
            did: DID_A.into(),
            device: dev_id.clone(),
        };
        let mut chain = AuditChain::new(&vault_str);
        chain
            .append(
                AuditAction::WorkloadIssued,
                1_700_000_000,
                &author,
                dev.signer(),
                Some("sub:ci"),
                BTreeMap::new(),
            )
            .unwrap();
        net.publish_audit_entry(&vault, &chain.entries()[0])
            .await
            .unwrap();

        let fetched = net.fetch_audit_entries(&vault).await.unwrap();
        assert_eq!(fetched, chain.entries());

        let contact = AccountKeys::generate();
        let contact_kem = contact.account().public_key();
        let shares = split_secret(b"recovery-secret-16", 2, 3).unwrap();
        let rec = seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: DID_A,
                issuer_device: Some(&dev_id),
                signer: dev.signer(),
                recipient_did: "did:plc:bob",
                recipient_device: None,
                recipient_kem: &contact_kem,
                generation: 1,
                now: 1_700_000_001,
            },
            &shares[0],
        )
        .unwrap();
        net.publish_recovery_share(&vault, &rec).await.unwrap();
        let fetched_shares = net.fetch_recovery_shares(&vault).await.unwrap();
        assert_eq!(fetched_shares, vec![(DID_A.to_owned(), rec)]);
    }

    const DID_B: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

    #[derive(Default, Clone, Copy, PartialEq, Eq)]
    enum MockOAuthScopeMode {
        #[default]
        Permissive,
        EnforcePairingSelf,
        EnforceVaultAndPairingSelf,
    }

    #[derive(Default)]
    struct MockPurgePdsState {
        public_records: BTreeMap<String, Vec<(String, bool)>>,
        spaces: BTreeMap<String, Vec<(String, String)>>,
        unlisted_spaces: HashSet<String>,
        extra_listed_spaces: Vec<String>,
        not_found_on_pairing_list: bool,
        not_found_on_deletes: bool,
        empty_records_on_missing_space: bool,
        scope_mode: MockOAuthScopeMode,
        rejected_space_record_deletes: HashSet<(String, String, String)>,
        rejected_delete_spaces: HashSet<String>,
        list_spaces_calls: Vec<(String, Option<String>)>,
        deleted_public: Vec<(String, String)>,
        deleted_space_records: Vec<(String, String, String)>,
        deleted_spaces: Vec<String>,
        page_size: usize,
    }

    fn parse_query_params(target: &str) -> HashMap<String, String> {
        let query = target.split_once('?').map_or("", |(_, q)| q);
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect()
    }

    fn paginate_slice<T: Clone>(
        items: &[T],
        cursor: Option<&str>,
        page_size: usize,
    ) -> (Vec<T>, Option<String>) {
        let start = cursor
            .and_then(|c| c.parse::<usize>().ok())
            .unwrap_or(0)
            .min(items.len());
        let step = page_size.max(1);
        let end = (start + step).min(items.len());
        let next = (end < items.len()).then(|| end.to_string());
        (items[start..end].to_vec(), next)
    }

    async fn read_http_request(s: &mut tokio::net::TcpStream) -> Option<(String, Vec<u8>)> {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 4096];
        let head_end = loop {
            let n = s.read(&mut tmp).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let content_len: usize = head
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.trim()
                    .eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        while buf.len() < head_end + content_len {
            let n = s.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        Some((head, buf[head_end..head_end + content_len].to_vec()))
    }

    fn mock_repo_list_records(
        st: &MockPurgePdsState,
        params: &HashMap<String, String>,
        page_size: usize,
    ) -> (u16, String) {
        let coll = params.get("collection").cloned().unwrap_or_default();
        let all = st.public_records.get(&coll).cloned().unwrap_or_default();
        let (slice, next) =
            paginate_slice(&all, params.get("cursor").map(String::as_str), page_size);
        let records: Vec<Value> = slice
            .into_iter()
            .map(|(rkey, use_uri)| {
                if use_uri {
                    json!({
                        "uri": format!("at://{DID_A}/{coll}/{rkey}"),
                        "cid": "bafyrec",
                        "value": { "rkey": rkey }
                    })
                } else {
                    json!({ "rkey": rkey, "value": {} })
                }
            })
            .collect();
        let mut out = json!({ "records": records });
        if let Some(c) = next {
            out["cursor"] = json!(c);
        }
        (200, out.to_string())
    }

    fn mock_repo_delete_record(st: &mut MockPurgePdsState, body: &[u8]) -> (u16, String) {
        let req: Value = serde_json::from_slice(body).unwrap();
        let coll = req["collection"].as_str().unwrap_or_default().to_owned();
        let rkey = req["rkey"].as_str().unwrap_or_default().to_owned();
        if st.not_found_on_deletes {
            return (
                400,
                json!({ "error": "RecordNotFound", "message": "gone" }).to_string(),
            );
        }
        let removed = st.public_records.get_mut(&coll).is_some_and(|vec| {
            let before = vec.len();
            vec.retain(|(k, _)| k != &rkey);
            vec.len() < before
        });
        if removed {
            st.deleted_public.push((coll, rkey));
            (200, json!({}).to_string())
        } else {
            (
                400,
                json!({ "error": "RecordNotFound", "message": "missing" }).to_string(),
            )
        }
    }

    fn mock_space_list_spaces(
        st: &mut MockPurgePdsState,
        params: &HashMap<String, String>,
        page_size: usize,
    ) -> (u16, String) {
        let ty = params.get("spaceType").map_or("", String::as_str);
        let space_did = params.get("spaceDid").map(String::as_str);
        st.list_spaces_calls
            .push((ty.to_owned(), space_did.map(str::to_owned)));
        if st.scope_mode != MockOAuthScopeMode::Permissive
            && ty == nsid::PAIRING_SPACE
            && space_did != Some(DID_A)
        {
            return (
                403,
                json!({
                    "error": "InvalidToken",
                    "message": "Missing required scope"
                })
                .to_string(),
            );
        }
        if st.scope_mode == MockOAuthScopeMode::EnforceVaultAndPairingSelf
            && ty == nsid::VAULT_SPACE
            && space_did != Some(DID_A)
        {
            return (
                403,
                json!({
                    "error": "InvalidToken",
                    "message": "Missing required scope"
                })
                .to_string(),
            );
        }
        if ty == nsid::PAIRING_SPACE && st.not_found_on_pairing_list {
            return (
                404,
                json!({ "error": "SpaceNotFound", "message": "no pairing spaces" }).to_string(),
            );
        }
        let mut matching: Vec<String> = st
            .spaces
            .keys()
            .filter(|s| !st.unlisted_spaces.contains(*s) && s.contains(&format!("/{ty}/")))
            .filter(|s| space_did.is_none_or(|did| s.starts_with(&format!("at:space/{did}/"))))
            .cloned()
            .collect();
        matching.extend(
            st.extra_listed_spaces
                .iter()
                .filter(|s| space_did.is_none_or(|did| s.starts_with(&format!("at:space/{did}/"))))
                .cloned(),
        );
        let (slice, next) = paginate_slice(
            &matching,
            params.get("cursor").map(String::as_str),
            page_size,
        );
        let spaces: Vec<Value> = slice.into_iter().map(|s| json!({ "space": s })).collect();
        let mut out = json!({ "spaces": spaces });
        if let Some(c) = next {
            out["cursor"] = json!(c);
        }
        (200, out.to_string())
    }

    fn mock_space_list_records(
        st: &MockPurgePdsState,
        params: &HashMap<String, String>,
        page_size: usize,
    ) -> (u16, String) {
        let space = params.get("space").cloned().unwrap_or_default();
        let Some(all) = st.spaces.get(&space).cloned() else {
            if st.empty_records_on_missing_space {
                return (200, json!({ "records": [] }).to_string());
            }
            return (
                404,
                json!({ "error": "SpaceNotFound", "message": "missing space" }).to_string(),
            );
        };
        let (slice, next) =
            paginate_slice(&all, params.get("cursor").map(String::as_str), page_size);
        let records: Vec<Value> = slice
            .into_iter()
            .map(|(coll, rkey)| json!({ "collection": coll, "rkey": rkey, "value": {} }))
            .collect();
        let mut out = json!({ "records": records });
        if let Some(c) = next {
            out["cursor"] = json!(c);
        }
        (200, out.to_string())
    }

    fn mock_space_delete_record(st: &mut MockPurgePdsState, body: &[u8]) -> (u16, String) {
        let req: Value = serde_json::from_slice(body).unwrap();
        let space = req["space"].as_str().unwrap_or_default().to_owned();
        let coll = req["collection"].as_str().unwrap_or_default().to_owned();
        let rkey = req["rkey"].as_str().unwrap_or_default().to_owned();
        if (st.scope_mode != MockOAuthScopeMode::Permissive && !is_dern_space_collection(&coll))
            || st.rejected_space_record_deletes.contains(&(
                space.clone(),
                coll.clone(),
                rkey.clone(),
            ))
        {
            return (
                403,
                json!({
                    "error": "InvalidToken",
                    "message": "Missing required scope"
                })
                .to_string(),
            );
        }
        if st.not_found_on_deletes {
            return (
                404,
                json!({ "error": "RecordNotFound", "message": "gone" }).to_string(),
            );
        }
        let removed = st.spaces.get_mut(&space).is_some_and(|vec| {
            let before = vec.len();
            vec.retain(|(c, k)| !(c == &coll && k == &rkey));
            vec.len() < before
        });
        if removed {
            st.deleted_space_records.push((space, coll, rkey));
            (200, json!({}).to_string())
        } else {
            (
                404,
                json!({ "error": "RecordNotFound", "message": "missing" }).to_string(),
            )
        }
    }

    fn mock_space_delete_space(st: &mut MockPurgePdsState, body: &[u8]) -> (u16, String) {
        let req: Value = serde_json::from_slice(body).unwrap();
        let space = req["space"].as_str().unwrap_or_default().to_owned();
        if st.rejected_delete_spaces.contains(&space) {
            return (
                403,
                json!({
                    "error": "InvalidToken",
                    "message": "Missing required scope"
                })
                .to_string(),
            );
        }
        if st.not_found_on_deletes {
            return (
                404,
                json!({ "error": "SpaceNotFound", "message": "gone" }).to_string(),
            );
        }
        if st.spaces.remove(&space).is_some() {
            st.deleted_spaces.push(space);
            (200, json!({}).to_string())
        } else {
            (
                404,
                json!({ "error": "SpaceNotFound", "message": "missing" }).to_string(),
            )
        }
    }

    async fn handle_mock_purge_request(
        head: &str,
        body: &[u8],
        state: &Arc<Mutex<MockPurgePdsState>>,
    ) -> (u16, String) {
        let target = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/");
        let path = target.split_once('?').map_or(target, |(p, _)| p);
        let params = parse_query_params(target);
        let mut st = state.lock().await;
        let page_size = if st.page_size == 0 { 100 } else { st.page_size };

        match path {
            "/xrpc/com.atproto.server.createSession" => (
                200,
                json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
            ),
            "/xrpc/com.atproto.repo.listRecords" => mock_repo_list_records(&st, &params, page_size),
            "/xrpc/com.atproto.repo.deleteRecord" => mock_repo_delete_record(&mut st, body),
            "/xrpc/com.atproto.space.listSpaces" => {
                mock_space_list_spaces(&mut st, &params, page_size)
            }
            "/xrpc/com.atproto.space.listRecords" => {
                mock_space_list_records(&st, &params, page_size)
            }
            "/xrpc/com.atproto.space.deleteRecord" => mock_space_delete_record(&mut st, body),
            "/xrpc/com.atproto.space.deleteSpace" => mock_space_delete_space(&mut st, body),
            _ => (404, json!({ "error": "NotFound" }).to_string()),
        }
    }

    async fn spawn_mock_purge_pds(state: Arc<Mutex<MockPurgePdsState>>) -> AtprotoNetwork {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let st = Arc::clone(&state);
                tokio::spawn(async move {
                    let Some((head, body)) = read_http_request(&mut s).await else {
                        return;
                    };
                    let (status, resp_body) = handle_mock_purge_request(&head, &body, &st).await;
                    let reason = match status {
                        200 => "OK",
                        400 => "Bad Request",
                        403 => "Forbidden",
                        404 => "Not Found",
                        _ => "Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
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
        AtprotoNetwork::new(session, Arc::new(StaticResolver(base)))
    }

    fn populated_mock_pds_state(
        personal: &str,
        team_owned: &str,
        team_bob: &str,
        pairing: &str,
        other_app_space: &str,
    ) -> MockPurgePdsState {
        let mut initial = MockPurgePdsState {
            page_size: 2,
            extra_listed_spaces: vec![other_app_space.to_owned()],
            ..Default::default()
        };
        initial
            .public_records
            .insert(nsid::ROOT.into(), vec![("self".into(), true)]);
        initial.public_records.insert(
            nsid::ROOT_ROTATION.into(),
            vec![
                ("r000000000001".into(), true),
                ("r000000000002".into(), false), // exercises `rec["rkey"]` fallback
                ("r000000000003".into(), true),
            ],
        );
        initial.public_records.insert(
            nsid::DEVICE.into(),
            vec![
                ("dev1".into(), true),
                ("dev2".into(), true),
                ("dev3".into(), true),
            ],
        );
        initial
            .public_records
            .insert(nsid::REVOCATION.into(), vec![("dev2".into(), true)]);
        initial.spaces.insert(
            personal.to_owned(),
            vec![
                (nsid::META.into(), "s000000000000".into()),
                (nsid::ENVELOPE.into(), "env1".into()),
                (nsid::ITEM.into(), "item1-0000000001".into()),
            ],
        );
        initial.spaces.insert(
            team_owned.to_owned(),
            vec![
                (nsid::META.into(), "s000000000000".into()),
                (nsid::AUDIT_LOG.into(), "a000000000000".into()),
            ],
        );
        initial.spaces.insert(
            team_bob.to_owned(),
            vec![
                (nsid::ITEM.into(), "bobitem-0000000001".into()),
                (nsid::ENVELOPE.into(), "env2".into()),
            ],
        );
        initial.spaces.insert(
            pairing.to_owned(),
            vec![
                (nsid::PAIRING_MESSAGE.into(), "dev1-0".into()),
                (nsid::PAIRING_MESSAGE.into(), "dev1-1".into()),
            ],
        );
        initial
    }

    #[tokio::test]
    async fn plan_and_purge_cover_paginated_public_vaults_pairing_and_skip_shared_spaces() {
        let personal = format!("at:space/{DID_A}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let team_owned = format!("at:space/{DID_A}/{}/team-owned", nsid::VAULT_SPACE);
        let team_bob = format!("at:space/{DID_B}/{}/team-bob", nsid::VAULT_SPACE);
        let pairing = format!("at:space/{DID_A}/{}/sess-1", nsid::PAIRING_SPACE);
        let other_app_space = format!("at:space/{DID_A}/app.example.chat/room-1");

        let identity = dern_core::identity::space_for(DID_A);
        let mut initial = populated_mock_pds_state(
            &personal,
            &team_owned,
            &team_bob,
            &pairing,
            &other_app_space,
        );
        initial.spaces.insert(
            identity.clone(),
            vec![
                (nsid::ROOT.into(), "r00".into()),
                (nsid::DEVICE.into(), "d00".into()),
                (nsid::IDENTITY_HEAD.into(), "h000000000000".into()),
            ],
        );
        let state = Arc::new(Mutex::new(initial));
        let net = spawn_mock_purge_pds(Arc::clone(&state)).await;

        let plan = net.plan_purge_pds().await.unwrap();
        assert_eq!(plan.did, DID_A);
        assert_eq!(plan.identity_space.as_deref(), Some(identity.as_str()));
        assert!(!plan.is_empty());
        assert_eq!(plan.total_public_records(), 8);
        assert_eq!(plan.public_records.get(nsid::ROOT), Some(&1));
        assert_eq!(plan.public_records.get(nsid::ROOT_ROTATION), Some(&3));
        assert_eq!(plan.public_records.get(nsid::DEVICE), Some(&3));
        assert_eq!(plan.public_records.get(nsid::REVOCATION), Some(&1));
        assert_eq!(
            plan.owned_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(plan.pairing_spaces, vec![pairing.clone()]);
        assert_eq!(plan.shared_vault_spaces, vec![team_bob.clone()]);
        assert_eq!(plan.own_space_record_count, 12);

        let plan_json = serde_json::to_value(&plan).unwrap();
        assert_eq!(plan_json["ownSpaceRecordCount"], 12);
        {
            let st = state.lock().await;
            assert_eq!(st.deleted_public, Vec::<(String, String)>::new());
            assert_eq!(
                st.deleted_space_records,
                Vec::<(String, String, String)>::new()
            );
            assert_eq!(st.deleted_spaces, Vec::<String>::new());
        }

        let report = net.purge_all_dern_records().await.unwrap();
        assert_eq!(report.did, DID_A);
        assert!(!report.is_empty());
        assert_eq!(report.deleted_public_records, 8);
        assert_eq!(report.deleted_space_records, 12);
        assert_eq!(
            report.deleted_identity_space.as_deref(),
            Some(identity.as_str())
        );
        assert_eq!(
            report.deleted_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(report.deleted_pairing_spaces, vec![pairing.clone()]);
        assert_eq!(report.skipped_shared_spaces, vec![team_bob.clone()]);

        let report_json = serde_json::to_value(&report).unwrap();
        assert_eq!(report_json["deletedPublicRecords"], 8);
        assert_eq!(report_json["skippedSharedSpaces"], json!([team_bob]));

        let st = state.lock().await;
        assert!(st.public_records.values().all(Vec::is_empty));
        assert!(!st.spaces.contains_key(&personal));
        assert!(!st.spaces.contains_key(&team_owned));
        assert!(!st.spaces.contains_key(&pairing));
        assert!(!st.spaces.contains_key(&identity));
        // The identity space goes last, so an interrupted purge still leaves
        // a verifiable account.
        assert_eq!(st.deleted_spaces.last(), Some(&identity));
        assert_eq!(st.spaces.get(&team_bob), Some(&Vec::new()));
        assert!(!st.deleted_spaces.contains(&team_bob));
        assert!(!st.deleted_spaces.contains(&other_app_space));
    }

    #[tokio::test]
    async fn purge_probes_unlisted_personal_vault_and_handles_not_found_and_empty_account() {
        // 1. Completely empty account (with 404 on pairing listSpaces & 404 on personal probe).
        let empty_state = Arc::new(Mutex::new(MockPurgePdsState {
            not_found_on_pairing_list: true,
            ..Default::default()
        }));
        let empty_net = spawn_mock_purge_pds(empty_state).await;
        let empty_plan = empty_net.plan_purge_pds().await.unwrap();
        assert!(empty_plan.is_empty());
        let empty_report = empty_net.purge_all_dern_records().await.unwrap();
        assert!(empty_report.is_empty());

        // 2. Unlisted personal vault is discovered by probe, and NotFound on deletes is idempotent.
        let personal = format!("at:space/{DID_A}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let mut probe_state = MockPurgePdsState::default();
        probe_state.unlisted_spaces.insert(personal.clone());
        probe_state.spaces.insert(
            personal.clone(),
            vec![
                (nsid::META.into(), "s000000000000".into()),
                (nsid::PASSKEY_RECOVERY.into(), "self".into()),
            ],
        );
        let state = Arc::new(Mutex::new(probe_state));
        let net = spawn_mock_purge_pds(Arc::clone(&state)).await;

        let plan = net.plan_purge_pds().await.unwrap();
        assert_eq!(plan.owned_vault_spaces, vec![personal.clone()]);
        assert_eq!(plan.own_space_record_count, 2);

        // Simulate concurrent deletion returning 404 on deleteRecord/deleteSpace.
        state.lock().await.not_found_on_deletes = true;
        let report = net.purge_all_dern_records().await.unwrap();
        assert_eq!(report.deleted_space_records, 0);
        assert_eq!(report.deleted_vault_spaces, Vec::<String>::new());

        // Normal deletion succeeds cleanly.
        state.lock().await.not_found_on_deletes = false;
        let report = net.purge_all_dern_records().await.unwrap();
        assert_eq!(report.deleted_space_records, 2);
        assert_eq!(report.deleted_vault_spaces, vec![personal]);

        // 3. Real PDS returns `200 {"records": []}` for deleted/missing personal spaces when
        // `listSpaces` omits them; follow-up plan and purge must both report empty.
        state.lock().await.empty_records_on_missing_space = true;
        let post_purge_plan = net.plan_purge_pds().await.unwrap();
        assert!(post_purge_plan.is_empty());
        let post_purge_report = net.purge_all_dern_records().await.unwrap();
        assert!(post_purge_report.is_empty());
    }

    #[tokio::test]
    async fn purge_rejects_malformed_uris_rkeys_spaces_and_cursor_cycles() {
        // Malformed public record URI / wrong DID / traversal rkey.
        let bad_rec = json!({
            "uri": format!("at://{DID_B}/{}/self", nsid::ROOT),
            "value": {}
        });
        assert!(extract_public_rkey(&bad_rec, DID_A, nsid::ROOT).is_err());

        let bad_rkey = json!({ "rkey": "../escape" });
        assert!(extract_public_rkey(&bad_rkey, DID_A, nsid::ROOT).is_err());

        let bad_space_rec = json!({
            "collection": "bad..nsid",
            "rkey": "self"
        });
        assert!(extract_space_record_ref(&bad_space_rec, DID_A).is_err());

        // Malformed space ref in listSpaces.
        assert!(
            parse_space_ref(
                "at:space/did:plc:bad/academy.rawkode.dern.vault/x",
                nsid::VAULT_SPACE,
                false
            )
            .is_err()
        );
        assert!(
            parse_space_ref(
                &format!("at:space/{DID_A}/{}/../evil", nsid::VAULT_SPACE),
                nsid::VAULT_SPACE,
                false,
            )
            .is_err()
        );

        // Cursor cycle in listRecords aborts plan_purge_pds cleanly.
        let (net_cycle, _) = mock_session(|req| {
            if req.contains("createSession") {
                (
                    200,
                    json!({ "did": DID_A, "accessJwt": "at", "refreshJwt": "rt" }).to_string(),
                )
            } else if req.contains("cursor=c1") {
                (200, json!({ "records": [], "cursor": "c2" }).to_string())
            } else {
                (200, json!({ "records": [], "cursor": "c1" }).to_string())
            }
        })
        .await;
        let err = net_cycle.plan_purge_pds().await.unwrap_err();
        assert!(err.to_string().contains("cycle"), "{err}");
    }

    #[tokio::test]
    async fn plan_and_purge_pass_space_did_for_pairing_under_oauth_scopes() {
        let personal = format!("at:space/{DID_A}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let team_owned = format!("at:space/{DID_A}/{}/team-owned", nsid::VAULT_SPACE);
        let team_bob = format!("at:space/{DID_B}/{}/team-bob", nsid::VAULT_SPACE);
        let pairing = format!("at:space/{DID_A}/{}/sess-oauth", nsid::PAIRING_SPACE);
        let other_app_space = format!("at:space/{DID_A}/app.example.chat/room-1");

        let mut initial = populated_mock_pds_state(
            &personal,
            &team_owned,
            &team_bob,
            &pairing,
            &other_app_space,
        );
        initial.scope_mode = MockOAuthScopeMode::EnforcePairingSelf;
        let state = Arc::new(Mutex::new(initial));
        let net = spawn_mock_purge_pds(Arc::clone(&state)).await;

        let plan = net.plan_purge_pds().await.unwrap();
        assert_eq!(plan.pairing_spaces, vec![pairing.clone()]);
        assert_eq!(
            plan.owned_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(plan.shared_vault_spaces, vec![team_bob.clone()]);

        let report = net.purge_all_dern_records().await.unwrap();
        assert_eq!(report.deleted_pairing_spaces, vec![pairing.clone()]);
        assert_eq!(
            report.deleted_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(report.skipped_shared_spaces, vec![team_bob]);

        let st = state.lock().await;
        assert!(
            st.list_spaces_calls
                .iter()
                .filter(|(ty, _)| ty == nsid::PAIRING_SPACE)
                .all(|(_, did)| did.as_deref() == Some(DID_A)),
            "expected all pairing listSpaces calls to pass spaceDid={DID_A}: {:?}",
            st.list_spaces_calls
        );
        assert!(!st.spaces.contains_key(&pairing));
    }

    #[tokio::test]
    async fn collect_purge_inventory_falls_back_to_space_did_on_vault_list_403() {
        let personal = format!("at:space/{DID_A}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let team_owned = format!("at:space/{DID_A}/{}/team-owned", nsid::VAULT_SPACE);
        let team_bob = format!("at:space/{DID_B}/{}/team-bob", nsid::VAULT_SPACE);
        let pairing = format!("at:space/{DID_A}/{}/sess-1", nsid::PAIRING_SPACE);
        let other_app_space = format!("at:space/{DID_A}/app.example.chat/room-1");

        let mut initial = populated_mock_pds_state(
            &personal,
            &team_owned,
            &team_bob,
            &pairing,
            &other_app_space,
        );
        initial.scope_mode = MockOAuthScopeMode::EnforceVaultAndPairingSelf;
        let state = Arc::new(Mutex::new(initial));
        let net = spawn_mock_purge_pds(Arc::clone(&state)).await;

        let plan = net.plan_purge_pds().await.unwrap();
        assert_eq!(
            plan.owned_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(plan.pairing_spaces, vec![pairing.clone()]);
        assert_eq!(plan.shared_vault_spaces, Vec::<String>::new());

        let report = net.purge_all_dern_records().await.unwrap();
        assert_eq!(
            report.deleted_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(report.deleted_pairing_spaces, vec![pairing.clone()]);

        let st = state.lock().await;
        assert!(
            st.list_spaces_calls
                .windows(2)
                .any(|w| w[0] == (nsid::VAULT_SPACE.into(), None)
                    && w[1] == (nsid::VAULT_SPACE.into(), Some(DID_A.into()))),
            "expected fallback from wildcard VAULT_SPACE to spaceDid={DID_A}: {:?}",
            st.list_spaces_calls
        );
        assert!(!st.spaces.contains_key(&personal));
        assert!(!st.spaces.contains_key(&team_owned));
        assert!(!st.spaces.contains_key(&pairing));
    }

    #[tokio::test]
    async fn purge_ignores_pds_policy_records_and_skips_owned_record_not_authorized() {
        let personal = format!("at:space/{DID_A}/{}/{PERSONAL_SKEY}", nsid::VAULT_SPACE);
        let team_owned = format!("at:space/{DID_A}/{}/team-owned", nsid::VAULT_SPACE);
        let pairing = format!("at:space/{DID_A}/{}/sess-policy", nsid::PAIRING_SPACE);

        let mut initial = MockPurgePdsState {
            scope_mode: MockOAuthScopeMode::EnforcePairingSelf,
            ..Default::default()
        };
        initial.spaces.insert(
            personal.clone(),
            vec![
                ("com.atproto.personalspace.policy".into(), "self".into()),
                (nsid::META.into(), "s000000000000".into()),
                (nsid::ITEM.into(), "item1".into()),
            ],
        );
        initial.spaces.insert(
            team_owned.clone(),
            vec![
                ("com.atproto.space.policy".into(), "self".into()),
                ("com.atproto.memberspace.member".into(), DID_A.into()),
                (nsid::META.into(), "s000000000000".into()),
                (nsid::INDEX.into(), "idx-protected".into()),
            ],
        );
        initial.spaces.insert(
            pairing.clone(),
            vec![
                ("com.atproto.space.policy".into(), "self".into()),
                (nsid::PAIRING_MESSAGE.into(), "dev1-0".into()),
                (nsid::PAIRING_MESSAGE.into(), "dev1-locked".into()),
            ],
        );
        initial.rejected_space_record_deletes.insert((
            team_owned.clone(),
            nsid::INDEX.into(),
            "idx-protected".into(),
        ));
        initial.rejected_space_record_deletes.insert((
            pairing.clone(),
            nsid::PAIRING_MESSAGE.into(),
            "dev1-locked".into(),
        ));

        let state = Arc::new(Mutex::new(initial));
        let net = spawn_mock_purge_pds(Arc::clone(&state)).await;

        let plan = net.plan_purge_pds().await.unwrap();
        assert_eq!(plan.own_space_record_count, 6);
        assert_eq!(
            plan.owned_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(plan.pairing_spaces, vec![pairing.clone()]);

        let report = net.purge_all_dern_records().await.unwrap();
        assert_eq!(report.deleted_space_records, 4);
        assert_eq!(
            report.deleted_vault_spaces,
            vec![personal.clone(), team_owned.clone()]
        );
        assert_eq!(report.deleted_pairing_spaces, vec![pairing.clone()]);

        let st = state.lock().await;
        assert!(
            st.deleted_space_records
                .iter()
                .all(|(_, coll, _)| is_dern_space_collection(coll)),
            "non-Dern records were passed to deleteRecord: {:?}",
            st.deleted_space_records
        );
        assert!(!st.spaces.contains_key(&personal));
        assert!(!st.spaces.contains_key(&team_owned));
        assert!(!st.spaces.contains_key(&pairing));
    }

    #[tokio::test]
    async fn purge_propagates_not_authorized_on_shared_spaces_and_delete_space() {
        let team_bob = format!("at:space/{DID_B}/{}/team-bob", nsid::VAULT_SPACE);
        let mut shared_err_state = MockPurgePdsState {
            scope_mode: MockOAuthScopeMode::EnforcePairingSelf,
            ..Default::default()
        };
        shared_err_state.spaces.insert(
            team_bob.clone(),
            vec![(nsid::ITEM.into(), "item-shared".into())],
        );
        shared_err_state.rejected_space_record_deletes.insert((
            team_bob,
            nsid::ITEM.into(),
            "item-shared".into(),
        ));
        let shared_net = spawn_mock_purge_pds(Arc::new(Mutex::new(shared_err_state))).await;
        assert!(matches!(
            shared_net.purge_all_dern_records().await,
            Err(Error::NotAuthorized(_))
        ));

        let owned = format!("at:space/{DID_A}/{}/team-owned", nsid::VAULT_SPACE);
        let mut delete_space_err_state = MockPurgePdsState {
            scope_mode: MockOAuthScopeMode::EnforcePairingSelf,
            ..Default::default()
        };
        delete_space_err_state
            .spaces
            .insert(owned.clone(), vec![(nsid::META.into(), "s0".into())]);
        delete_space_err_state.rejected_delete_spaces.insert(owned);
        let delete_space_net =
            spawn_mock_purge_pds(Arc::new(Mutex::new(delete_space_err_state))).await;
        assert!(matches!(
            delete_space_net.purge_all_dern_records().await,
            Err(Error::NotAuthorized(_))
        ));
    }
}

#[cfg(test)]
mod delta_tests {
    use super::*;

    #[test]
    fn require_checkpoint_and_final_values_across_pages() {
        assert_eq!(
            preceding_tid("3aaaaaaaaaa22").as_deref(),
            Some("3aaaaaaaaa7zz")
        );
        let base = SyncCursor {
            vault: VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/test")
                .unwrap(),
            repo_did: "did:plc:alice".into(),
            rev: Some("a".into()),
            last_rkeys: BTreeMap::new(),
            updated_at: 0,
        };
        let missing = json!({"rev":"b","collection":"items","rkey":"1","cid":"old"});
        assert!(
            SpaceOps::default()
                .extend(std::slice::from_ref(&missing), "a", "c")
                .is_none()
        );
        let mut ops = SpaceOps::default();
        ops.extend(&[json!({"rev":"a"}), missing], "a", "c")
            .unwrap();
        assert!(ops.extend(&[json!({"rev":"a"})], "a", "c").is_none());
        ops.extend(
            &[
                json!({"rev":"c","collection":"items","rkey":"1","cid":"new","value":{"x":1}}),
                json!({"rev":"c","collection":"items","rkey":"2","cid":null}),
            ],
            "a",
            "c",
        )
        .unwrap();
        let RepoDelta::Incremental {
            upserted,
            deleted,
            cursor,
            ..
        } = ops.finish(&base, "c").unwrap()
        else {
            panic!()
        };
        assert_eq!(upserted[0].value, json!({"x":1}));
        assert_eq!(deleted, vec![("items".into(), "2".into())]);
        assert_eq!(cursor.rev.as_deref(), Some("c"));
    }
}
