//! `ATProto` personal space transport for `academy.rawkode.sough.library`.

use std::collections::HashSet;

use async_trait::async_trait;
use serde_json::json;
use sough_core::model::{SpaceRecord, SpaceRef};
use sough_core::nsid;
use sough_core::ports::SpaceTransport;
use sough_core::{Error, Result};

use crate::xrpc::Session;

const MAX_PAGES: usize = 500;
const MAX_RECORDS: usize = 50_000;

/// [`SpaceTransport`] backed by a signed-in user's PDS personal space.
pub struct AtprotoSpaceTransport {
    session: Session,
}

impl AtprotoSpaceTransport {
    /// Creates a space transport using `session`.
    #[must_use]
    pub fn new(session: Session) -> Self {
        Self { session }
    }

    /// Borrows the underlying PDS session.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }
    async fn library_revision(&self) -> Result<Option<String>> {
        self.session.ensure_library_scope()?;
        let expected = SpaceRef::personal_library(self.session.did());
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        for _ in 0..MAX_PAGES {
            let mut params = vec![("spaceType", nsid::LIBRARY_SPACE), ("limit", "100")];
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
            for sp in spaces {
                if sp["space"]
                    .as_str()
                    .ok_or_else(|| Error::Protocol("Malformed space list".into()))?
                    == expected.as_str()
                {
                    // Newly created spaces have no repo revision until the first write.
                    let revision = sp["repoRev"].as_str().unwrap_or_default();
                    return Ok(Some(revision.to_owned()));
                }
            }
            if res
                .get("cursor")
                .is_some_and(|v| v.as_str().is_none_or(str::is_empty))
            {
                return Err(Error::Protocol("Invalid pagination cursor".into()));
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(
                            "space.listSpaces: pagination cursor cycle".into(),
                        ));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => return Ok(None),
            }
        }

        Err(Error::Protocol("Incomplete space list".into()))
    }
}

#[async_trait]
impl SpaceTransport for AtprotoSpaceTransport {
    fn did(&self) -> &str {
        self.session.did()
    }

    async fn library_exists(&self) -> Result<bool> {
        Ok(self.library_revision().await?.is_some())
    }

    async fn library_repo_exists(&self) -> Result<bool> {
        Ok(self
            .library_revision()
            .await?
            .is_some_and(|rev| !rev.is_empty()))
    }

    async fn ensure_library_space(&self) -> Result<SpaceRef> {
        let expected = SpaceRef::personal_library(self.session.did());
        if self.library_exists().await? {
            return Ok(expected);
        }
        let body = json!({
            "spaceType": nsid::LIBRARY_SPACE,
            "skey": nsid::LIBRARY_SKEY,
            "policy": { "$type": "com.atproto.personalspace.policy" },
        });
        let created = self
            .session
            .procedure("com.atproto.space.createSpace", &body)
            .await?;
        let raw = created["space"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| expected.as_str());
        SpaceRef::parse(raw)
    }

    async fn list_records(&self, space: &SpaceRef) -> Result<Vec<SpaceRecord>> {
        if space.as_str() != SpaceRef::personal_library(self.did()).as_str() {
            return Err(Error::Protocol("Wrong library space".into()));
        }
        let rev = self
            .library_revision()
            .await?
            .ok_or_else(|| Error::NotFound("Missing Sough library".into()))?;
        let mut out = Vec::new();
        let mut cursor = String::new();
        let mut seen_cursors = HashSet::new();
        for _ in 0..MAX_PAGES {
            let mut params = vec![
                ("space", space.as_str()),
                ("repo", self.session.did()),
                ("limit", "1000"),
            ];
            if !cursor.is_empty() {
                params.push(("cursor", &cursor));
            }
            let res = self
                .session
                .query("com.atproto.space.listRecords", &params)
                .await?;
            let records = res["records"]
                .as_array()
                .ok_or_else(|| Error::malformed("space.listRecords", "missing records array"))?;
            if records.len() == 1000 && res.get("cursor").is_none() {
                return Err(Error::Protocol("Missing continuation cursor".into()));
            }
            for rec in records {
                if out.len() >= MAX_RECORDS {
                    return Err(Error::Protocol(format!(
                        "space.listRecords exceeded {MAX_RECORDS} records"
                    )));
                }
                out.push(SpaceRecord {
                    collection: rec["collection"].as_str().unwrap_or_default().to_owned(),
                    rkey: rec["rkey"].as_str().unwrap_or_default().to_owned(),
                    value: rec["value"].clone(),
                });
            }
            if res
                .get("cursor")
                .is_some_and(|v| v.as_str().is_none_or(str::is_empty))
            {
                return Err(Error::Protocol("Invalid pagination cursor".into()));
            }
            match res["cursor"].as_str() {
                Some(c) if !c.is_empty() => {
                    if !seen_cursors.insert(c.to_owned()) {
                        return Err(Error::Protocol(
                            "space.listRecords: pagination cursor cycle".into(),
                        ));
                    }
                    c.clone_into(&mut cursor);
                }
                _ => {
                    if self.library_revision().await? != Some(rev) {
                        return Err(Error::Conflict(
                            "Library changed during pagination. Retry sync.".into(),
                        ));
                    }
                    return Ok(out);
                }
            }
        }
        Err(Error::Protocol(format!(
            "space.listRecords exceeded {MAX_PAGES} pages"
        )))
    }

    async fn create_record(&self, space: &SpaceRef, record: &SpaceRecord) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.space.createRecord",
                &json!({
                    "space": space.as_str(),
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

    async fn put_record(&self, space: &SpaceRef, record: &SpaceRecord) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.space.putRecord",
                &json!({
                    "space": space.as_str(),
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

    async fn delete_record(&self, space: &SpaceRef, collection: &str, rkey: &str) -> Result<()> {
        self.session
            .procedure(
                "com.atproto.space.deleteRecord",
                &json!({
                    "space": space.as_str(),
                    "repo": self.session.did(),
                    "collection": collection,
                    "rkey": rkey,
                }),
            )
            .await
            .map(|_| ())
    }
}
