//! A repository's OCI images: the blobs, manifests and tags pushed to the forge's registry
//! under the repository's path. The bytes live in the object store, shared by every repository
//! and addressed by digest; this actor holds which of them belong to the repository and what
//! each tag points at, and appends a `registry.*` event for every change, in the same
//! transaction.
//!
//! An image name is the repository's path, optionally followed by sub-names
//! (`acme/api` and `acme/api/worker`); the actor keys everything by the part after the
//! repository's path, `""` for the repository's own image.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use rivetkit::Handler;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::actors::repo::Repo;
use crate::event_log::append;
use crate::outbox::SubscriberSource;
use crate::sql::{now_ms, param_integer, param_optional_text, param_text, text};

/// `oci_blobs` holds the blobs pushed or mounted under an image, `oci_manifests` its manifests
/// and `oci_tags` what each of its tags points at.
pub(crate) const OCI_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS oci_blobs (
        name TEXT NOT NULL,
        digest TEXT NOT NULL,
        added_at INTEGER NOT NULL,
        PRIMARY KEY (name, digest)
    );
    CREATE TABLE IF NOT EXISTS oci_manifests (
        name TEXT NOT NULL,
        digest TEXT NOT NULL,
        media_type TEXT NOT NULL,
        artifact_type TEXT,
        subject TEXT,
        size INTEGER NOT NULL,
        pushed_by TEXT NOT NULL,
        pushed_at INTEGER NOT NULL,
        PRIMARY KEY (name, digest)
    );
    CREATE TABLE IF NOT EXISTS oci_tags (
        name TEXT NOT NULL,
        tag TEXT NOT NULL,
        digest TEXT NOT NULL,
        pushed_by TEXT NOT NULL,
        updated_at INTEGER NOT NULL,
        PRIMARY KEY (name, tag)
    );
";

/// The most tags one listing answers with.
pub const OCI_TAGS_MAX: usize = 10_000;

/// Records that a blob was uploaded or mounted under image `name`. Repeating it changes
/// nothing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecordOciBlob {
    /// The image, relative to the repository's path.
    pub name: String,
    /// The blob's digest.
    pub digest: String,
}

impl Action for RecordOciBlob {
    type Output = ();

    const NAME: &'static str = "recordOciBlob";
}

/// Whether image `name` holds blob `digest`, as a blob or as one of its manifests.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OciBlobQuery {
    /// The image, relative to the repository's path.
    pub name: String,
    /// The digest.
    pub digest: String,
}

impl Action for OciBlobQuery {
    type Output = bool;

    const NAME: &'static str = "ociBlob";
}

/// The digest of the manifest image `name` holds as `reference`, a tag or a digest.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolveOciManifest {
    /// The image, relative to the repository's path.
    pub name: String,
    /// A tag, or a manifest digest.
    pub reference: String,
}

impl Action for ResolveOciManifest {
    type Output = Option<String>;

    const NAME: &'static str = "resolveOciManifest";
}

/// Image `name`'s tags, sorted, at most [`OCI_TAGS_MAX`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ListOciTags {
    /// The image, relative to the repository's path.
    pub name: String,
}

impl Action for ListOciTags {
    type Output = Vec<String>;

    const NAME: &'static str = "listOciTags";
}

/// Records a manifest pushed under image `name`, and the tag it was pushed as. The manifest's
/// bytes are already in the object store.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PutOciManifest {
    /// The image, relative to the repository's path.
    pub name: String,
    /// The manifest's digest.
    pub digest: String,
    /// Its media type.
    pub media_type: String,
    /// Its `artifactType`, or the config's media type for an artifact manifest.
    pub artifact_type: Option<String>,
    /// The digest of the manifest its `subject` names.
    pub subject: Option<String>,
    /// Its size in bytes.
    pub size: u64,
    /// The blobs it names (config and layers), which the image must hold.
    pub blobs: Vec<String>,
    /// The manifests it names (an index's), which the image must hold.
    pub manifests: Vec<String>,
    /// Its annotations.
    pub annotations: BTreeMap<String, String>,
    /// The tag it was pushed as, if it was pushed by tag.
    pub tag: Option<String>,
    /// The account that pushed it.
    pub pusher: String,
}

impl Action for PutOciManifest {
    type Output = PutOciManifestReply;

    const NAME: &'static str = "putOciManifest";
}

/// What [`PutOciManifest`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PutOciManifestReply {
    /// The manifest is recorded; `previous` is what the tag pointed at before, if anything.
    Stored {
        /// The tag's previous digest.
        previous: Option<String>,
    },
    /// The image does not hold these blobs or manifests, so nothing was recorded.
    Missing(Vec<String>),
}

/// The image's full name: the repository's path, and the sub-name after it.
fn full_name(path: &str, name: &str) -> String {
    if name.is_empty() {
        path.to_owned()
    } else {
        format!("{path}/{name}")
    }
}

impl Handler<RecordOciBlob> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: RecordOciBlob) -> Result<()> {
        ctx.sql()
            .execute(
                "INSERT OR IGNORE INTO oci_blobs (name, digest, added_at) VALUES (?, ?, ?)",
                Some(vec![
                    param_text(action.name),
                    param_text(action.digest),
                    param_integer(now_ms()),
                ]),
            )
            .await?;
        Ok(())
    }
}

impl Handler<OciBlobQuery> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: OciBlobQuery) -> Result<bool> {
        let rows = ctx
            .sql()
            .query(
                "SELECT 1 FROM oci_blobs WHERE name = ?1 AND digest = ?2
                 UNION ALL SELECT 1 FROM oci_manifests WHERE name = ?1 AND digest = ?2
                 LIMIT 1",
                Some(vec![param_text(action.name), param_text(action.digest)]),
            )
            .await?;
        Ok(!rows.rows.is_empty())
    }
}

impl Handler<ResolveOciManifest> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ResolveOciManifest,
    ) -> Result<Option<String>> {
        let query = if action.reference.starts_with("sha256:") {
            "SELECT digest FROM oci_manifests WHERE name = ? AND digest = ?"
        } else {
            "SELECT digest FROM oci_tags WHERE name = ? AND tag = ?"
        };
        let rows = ctx
            .sql()
            .query(
                query,
                Some(vec![param_text(action.name), param_text(action.reference)]),
            )
            .await?;
        rows.rows.first().map(|row| text(row, 0)).transpose()
    }
}

impl Handler<ListOciTags> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ListOciTags) -> Result<Vec<String>> {
        let rows = ctx
            .sql()
            .query(
                "SELECT tag FROM oci_tags WHERE name = ? ORDER BY tag LIMIT ?",
                Some(vec![
                    param_text(action.name),
                    param_integer(i64::try_from(OCI_TAGS_MAX)?),
                ]),
            )
            .await?;
        rows.rows.iter().map(|row| text(row, 0)).collect()
    }
}

impl Handler<PutOciManifest> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PutOciManifest,
    ) -> Result<PutOciManifestReply> {
        let path = self.node(&ctx).await?.path.to_string();
        let source = self.source();
        let (reply, appended) = ctx
            .sql()
            .transaction(
                move |tx| async move {
                    let mut missing = Vec::new();
                    for (digest, table) in action
                        .blobs
                        .iter()
                        .map(|d| (d, "oci_blobs"))
                        .chain(action.manifests.iter().map(|d| (d, "oci_manifests")))
                    {
                        let held = tx
                            .execute(
                                &format!("SELECT 1 FROM {table} WHERE name = ? AND digest = ?"),
                                Some(vec![
                                    param_text(action.name.as_str()),
                                    param_text(digest.as_str()),
                                ]),
                            )
                            .await?;
                        if held.rows.is_empty() && !missing.contains(digest) {
                            missing.push(digest.clone());
                        }
                    }
                    if !missing.is_empty() {
                        return Ok((PutOciManifestReply::Missing(missing), false));
                    }
                    let image = full_name(&path, &action.name);
                    let now = now_ms();
                    let inserted = tx
                        .execute(
                            "INSERT OR IGNORE INTO oci_manifests
                               (name, digest, media_type, artifact_type, subject, size,
                                pushed_by, pushed_at)
                             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                            Some(vec![
                                param_text(action.name.as_str()),
                                param_text(action.digest.as_str()),
                                param_text(action.media_type.as_str()),
                                param_optional_text(action.artifact_type.clone()),
                                param_optional_text(action.subject.clone()),
                                param_integer(i64::try_from(action.size)?),
                                param_text(action.pusher.as_str()),
                                param_integer(now),
                            ]),
                        )
                        .await?;
                    let mut appended = false;
                    if inserted.changes == 1 {
                        let data = json!({
                            "image": image,
                            "name": action.name,
                            "digest": action.digest,
                            "media_type": action.media_type,
                            "artifact_type": action.artifact_type,
                            "subject": action.subject,
                            "size": action.size,
                            "annotations": action.annotations,
                            "tag": action.tag,
                            "pusher": action.pusher,
                        });
                        append(&tx, &source, "registry.manifest.pushed", data).await?;
                        appended = true;
                    }
                    let mut previous = None;
                    if let Some(tag) = &action.tag {
                        let before = tx
                            .execute(
                                "SELECT digest FROM oci_tags WHERE name = ? AND tag = ?",
                                Some(vec![
                                    param_text(action.name.as_str()),
                                    param_text(tag.as_str()),
                                ]),
                            )
                            .await?;
                        previous = before.rows.first().map(|row| text(row, 0)).transpose()?;
                        if previous.as_deref() != Some(action.digest.as_str()) {
                            tx.execute(
                                "INSERT INTO oci_tags (name, tag, digest, pushed_by, updated_at)
                                 VALUES (?, ?, ?, ?, ?)
                                 ON CONFLICT (name, tag) DO UPDATE SET digest = excluded.digest,
                                   pushed_by = excluded.pushed_by,
                                   updated_at = excluded.updated_at",
                                Some(vec![
                                    param_text(action.name.as_str()),
                                    param_text(tag.as_str()),
                                    param_text(action.digest.as_str()),
                                    param_text(action.pusher.as_str()),
                                    param_integer(now),
                                ]),
                            )
                            .await?;
                            let data = json!({
                                "image": image,
                                "name": action.name,
                                "tag": tag,
                                "digest": action.digest,
                                "previous": previous,
                                "pusher": action.pusher,
                            });
                            append(&tx, &source, "registry.tag.updated", data).await?;
                            appended = true;
                        }
                    }
                    Ok((PutOciManifestReply::Stored { previous }, appended))
                },
                SqliteTransactionOptions {
                    name: Some("put_oci_manifest"),
                    timeout: None,
                },
            )
            .await?;
        if appended {
            self.outbox.flush_later(&ctx, SubscriberSource::Forge);
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::full_name;

    #[test]
    fn image_names_follow_the_repository_path() {
        assert_eq!(full_name("acme/api", ""), "acme/api");
        assert_eq!(full_name("acme/api", "worker"), "acme/api/worker");
    }
}
