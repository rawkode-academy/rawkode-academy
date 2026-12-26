//! A repository's OCI images: the blobs, manifests and tags pushed to the forge's registry
//! under the repository's path. The bytes live in the object store, shared by every repository
//! and addressed by digest; this actor holds which of them belong to the repository and what
//! each tag points at, and appends a `registry.*` event for every change, in the same
//! transaction.
//!
//! An image name is the repository's path, optionally followed by sub-names
//! (`acme/api` and `acme/api/worker`); the actor keys everything by the part after the
//! repository's path, `""` for the repository's own image.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use object_store::ObjectStoreExt;
use rivetkit::Handler;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::actors::repo::Repo;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::ci::registry::ReleaseTag;
use crate::event_log::append;
use crate::outbox::SubscriberSource;
use crate::services::services;
use crate::sql::{integer, now_ms, param_integer, param_optional_text, param_text, text};

/// The most manifests a single promoted image index may transitively reference.
const MAX_PROMOTED_MANIFESTS: usize = 256;

/// `oci_blobs` holds the blobs pushed or mounted under an image, `oci_manifests` its manifests
/// and `oci_tags` what each of its tags points at. `oci_release_tags` holds the tags that CI
/// moved, with the attempt that did. Only CI tags an image that has one.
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
    CREATE TABLE IF NOT EXISTS oci_release_tags (
        name TEXT NOT NULL,
        tag TEXT NOT NULL,
        release_order INTEGER NOT NULL,
        attempt_id TEXT NOT NULL,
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

/// The images under `prefix` (the image `prefix` itself and every sub-name below it) whose tag
/// `tag` exists, with the digest it points at.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ListOciTagged {
    /// The image name, relative to the repository's path, to look under.
    pub prefix: String,
    /// The tag to look for.
    pub tag: String,
}

impl Action for ListOciTagged {
    type Output = Vec<(String, String)>;

    const NAME: &'static str = "listOciTagged";
}

/// Copies what image `from` holds into image `to` and points `to`'s tag `tag` at `digest`,
/// once `from`'s tag `tag` points at `digest`. CI uses it to promote an image an attempt pushed
/// to its quarantine name, after the attempt passed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PromoteOciImage {
    /// The image to copy from, relative to the repository's path.
    pub from: String,
    /// The image to copy into, relative to the repository's path.
    pub to: String,
    /// The tag, the same in both.
    pub tag: String,
    /// The manifest digest `from`'s tag must point at.
    pub digest: String,
    /// The manifest's annotations, for the event.
    pub annotations: BTreeMap<String, String>,
    /// Who promotes it, recorded as the pusher.
    pub pusher: String,
}

impl Action for PromoteOciImage {
    type Output = PromoteOciImageReply;

    const NAME: &'static str = "promoteOciImage";
}

/// Points a release tag at an image that the attempt promoted, once the repository holds every
/// image that one uses.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MoveReleaseTag {
    /// The image and its tag.
    pub release: ReleaseTag,
    /// The manifest digest to point it at.
    pub digest: String,
    /// The images it uses, as name relative to the repository's path and digest.
    pub images: Vec<(String, String)>,
    /// The attempt's place among those that passed with a release tag. A tag never moves for one
    /// before the last that moved it.
    pub order: i64,
    /// The run.
    pub run_id: String,
    /// The attempt.
    pub attempt_id: String,
}

impl Action for MoveReleaseTag {
    type Output = MoveReleaseTagReply;

    const NAME: &'static str = "moveReleaseTag";
}

/// What [`MoveReleaseTag`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoveReleaseTagReply {
    /// The tag points at the digest; `previous` is what it pointed at before.
    Moved {
        /// The tag's previous digest.
        previous: Option<String>,
    },
    /// The repository doesn't hold these images, so nothing changed.
    Missing(Vec<String>),
    /// An attempt that passed later moved the tag already, so nothing changed.
    Late,
}

/// What [`PromoteOciImage`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromoteOciImageReply {
    /// `to`'s tag points at the digest; `previous` is what it pointed at before.
    Promoted {
        /// The tag's previous digest.
        previous: Option<String>,
    },
    /// `from`'s tag no longer points at the digest, so nothing changed.
    Moved,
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
    /// The image has a release tag, so only CI may tag it, and nothing was recorded.
    Protected,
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
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", RecordOciBlob::NAME, async move {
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
        })
        .await
    }
}

impl Handler<OciBlobQuery> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: OciBlobQuery) -> Result<bool> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", OciBlobQuery::NAME, async move {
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
        })
        .await
    }
}

impl Handler<ResolveOciManifest> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ResolveOciManifest,
    ) -> Result<Option<String>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ResolveOciManifest::NAME, async move {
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
        })
        .await
    }
}

impl Handler<ListOciTags> for Repo {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: ListOciTags) -> Result<Vec<String>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ListOciTags::NAME, async move {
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
        })
        .await
    }
}

impl Handler<PutOciManifest> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PutOciManifest,
    ) -> Result<PutOciManifestReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", PutOciManifest::NAME, async move {
            let path = self.node(&ctx).await?.path.to_string();
            let source = self.source();
            let (reply, appended) =
                crate::sql::run_tx(ctx.sql(), "put_oci_manifest", move |tx| async move {
                    if action.tag.is_some() {
                        let released = tx
                            .execute(
                                "SELECT 1 FROM oci_release_tags WHERE name = ? LIMIT 1",
                                Some(vec![param_text(action.name.as_str())]),
                            )
                            .await?;
                        if !released.rows.is_empty() {
                            return Ok((PutOciManifestReply::Protected, false));
                        }
                    }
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
                })
                .await?;
            if appended {
                self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            }
            Ok(reply)
        })
        .await
    }
}

impl Handler<ListOciTagged> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ListOciTagged,
    ) -> Result<Vec<(String, String)>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ListOciTagged::NAME, async move {
            let rows = if action.prefix.is_empty() {
                ctx.sql()
                    .query(
                        "SELECT name, digest FROM oci_tags
                         WHERE tag = ?1
                         ORDER BY name LIMIT ?2",
                        Some(vec![
                            param_text(action.tag),
                            param_integer(i64::try_from(OCI_TAGS_MAX)?),
                        ]),
                    )
                    .await?
            } else {
                ctx.sql()
                    .query(
                        "SELECT name, digest FROM oci_tags
                         WHERE tag = ?1 AND (name = ?2 OR substr(name, 1, length(?2) + 1) = ?2 || '/')
                         ORDER BY name LIMIT ?3",
                        Some(vec![
                            param_text(action.tag),
                            param_text(action.prefix),
                            param_integer(i64::try_from(OCI_TAGS_MAX)?),
                        ]),
                    )
                    .await?
            };
            rows.rows
                .iter()
                .map(|row| Ok((text(row, 0)?, text(row, 1)?)))
                .collect()
        })
        .await
    }
}

/// Validates a `sha256:<64 lowercase hex>` digest and returns its hex part.
fn sha256_hex(digest: &str) -> Result<&str> {
    let hex = digest
        .strip_prefix("sha256:")
        .ok_or_else(|| anyhow!("unsupported OCI digest {digest:?}"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        bail!("invalid OCI digest {digest:?}");
    }
    Ok(hex)
}

/// Collects the transitive set of `(manifests, blobs)` referenced by `root_digest` from the
/// object store, verifying every manifest's digest before parsing its descriptors.
async fn collect_oci_references(
    objects: &dyn object_store::ObjectStore,
    root_digest: &str,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    let mut manifests = BTreeSet::new();
    let mut blobs = BTreeSet::new();
    let mut pending = vec![root_digest.to_owned()];

    while let Some(digest) = pending.pop() {
        if !manifests.insert(digest.clone()) {
            continue;
        }
        if manifests.len() > MAX_PROMOTED_MANIFESTS {
            bail!("promoted image references more than {MAX_PROMOTED_MANIFESTS} manifests");
        }
        let hex = sha256_hex(&digest)?;
        let path = object_store::path::Path::from(format!("registry/blobs/sha256/{hex}"));
        let bytes = objects
            .get(&path)
            .await
            .map_err(|e| anyhow!("read manifest {digest}: {e}"))?
            .bytes()
            .await
            .map_err(|e| anyhow!("read manifest {digest}: {e}"))?;
        if hex::encode(Sha256::digest(&bytes)) != hex {
            bail!("manifest {digest} does not match its digest");
        }
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|e| anyhow!("parse manifest {digest}: {e}"))?;
        if let Some(children) = value.get("manifests").and_then(serde_json::Value::as_array) {
            for child in children {
                let child_digest = child
                    .get("digest")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| anyhow!("index {digest} has a descriptor without a digest"))?;
                sha256_hex(child_digest)?;
                if !manifests.contains(child_digest) {
                    pending.push(child_digest.to_owned());
                }
            }
        } else {
            if let Some(config) = value.get("config").and_then(serde_json::Value::as_object) {
                let config_digest = config
                    .get("digest")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| anyhow!("manifest {digest} config has no digest"))?;
                sha256_hex(config_digest)?;
                blobs.insert(config_digest.to_owned());
            }
            if let Some(layers) = value.get("layers").and_then(serde_json::Value::as_array) {
                for layer in layers {
                    let layer_digest = layer
                        .get("digest")
                        .and_then(serde_json::Value::as_str)
                        .ok_or_else(|| anyhow!("manifest {digest} layer has no digest"))?;
                    sha256_hex(layer_digest)?;
                    blobs.insert(layer_digest.to_owned());
                }
            }
        }
    }

    Ok((manifests, blobs))
}

impl Handler<PromoteOciImage> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: PromoteOciImage,
    ) -> Result<PromoteOciImageReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", PromoteOciImage::NAME, async move {
            let result: Result<PromoteOciImageReply> = async {
                // Fast check before touching the object store: if `from`'s tag already moved, skip.
                let current = ctx
                    .sql()
                    .query(
                        "SELECT digest FROM oci_tags WHERE name = ? AND tag = ?",
                        Some(vec![
                            param_text(action.from.as_str()),
                            param_text(action.tag.as_str()),
                        ]),
                    )
                    .await?;
                let current = current.rows.first().map(|row| text(row, 0)).transpose()?;
                if current.as_deref() != Some(action.digest.as_str()) {
                    return Ok(PromoteOciImageReply::Moved);
                }

                let objects = services()?.objects.clone();
                let (referenced_manifests, referenced_blobs) =
                    collect_oci_references(objects.as_ref(), &action.digest).await?;

                let path = self.node(&ctx).await?.path.to_string();
                let source = self.source();
                let (reply, appended) =
                    crate::sql::run_tx(ctx.sql(), "promote_oci_image", move |tx| async move {
                        let current = tx
                            .execute(
                                "SELECT digest FROM oci_tags WHERE name = ? AND tag = ?",
                                Some(vec![
                                    param_text(action.from.as_str()),
                                    param_text(action.tag.as_str()),
                                ]),
                            )
                            .await?;
                        let current = current.rows.first().map(|row| text(row, 0)).transpose()?;
                        if current.as_deref() != Some(action.digest.as_str()) {
                            return Ok((PromoteOciImageReply::Moved, false));
                        }
                        let now = now_ms();
                        for digest in &referenced_blobs {
                            tx.execute(
                                "INSERT OR IGNORE INTO oci_blobs (name, digest, added_at)
                                 SELECT ?1, digest, ?3 FROM oci_blobs WHERE name = ?2 AND digest = ?4",
                                Some(vec![
                                    param_text(action.to.as_str()),
                                    param_text(action.from.as_str()),
                                    param_integer(now),
                                    param_text(digest.as_str()),
                                ]),
                            )
                            .await?;
                        }
                        let mut copied_changes: i64 = 0;
                        for digest in &referenced_manifests {
                            let copied = tx
                                .execute(
                                    "INSERT OR IGNORE INTO oci_manifests
                                       (name, digest, media_type, artifact_type, subject, size,
                                        pushed_by, pushed_at)
                                     SELECT ?1, digest, media_type, artifact_type, subject, size, ?3, ?4
                                     FROM oci_manifests WHERE name = ?2 AND digest = ?5",
                                    Some(vec![
                                        param_text(action.to.as_str()),
                                        param_text(action.from.as_str()),
                                        param_text(action.pusher.as_str()),
                                        param_integer(now),
                                        param_text(digest.as_str()),
                                    ]),
                                )
                                .await?;
                            copied_changes = copied_changes.saturating_add(copied.changes);
                        }
                        let image = full_name(&path, &action.to);
                        let from_image = full_name(&path, &action.from);
                        let mut appended = false;
                        if copied_changes > 0 {
                            let manifest = tx
                                .execute(
                                    "SELECT media_type, artifact_type, subject, size
                                     FROM oci_manifests WHERE name = ? AND digest = ?",
                                    Some(vec![
                                        param_text(action.to.as_str()),
                                        param_text(action.digest.as_str()),
                                    ]),
                                )
                                .await?;
                            if let Some(row) = manifest.rows.first() {
                                let data = json!({
                                    "image": image,
                                    "name": action.to,
                                    "digest": action.digest,
                                    "media_type": text(row, 0)?,
                                    "artifact_type": crate::sql::optional_text(row, 1)?,
                                    "subject": crate::sql::optional_text(row, 2)?,
                                    "size": crate::sql::integer(row, 3)?,
                                    "annotations": action.annotations,
                                    "tag": action.tag,
                                    "pusher": action.pusher,
                                    "promoted_from": from_image,
                                });
                                append(&tx, &source, "registry.manifest.pushed", data).await?;
                                appended = true;
                            }
                        }
                        let before = tx
                            .execute(
                                "SELECT digest FROM oci_tags WHERE name = ? AND tag = ?",
                                Some(vec![
                                    param_text(action.to.as_str()),
                                    param_text(action.tag.as_str()),
                                ]),
                            )
                            .await?;
                        let previous = before.rows.first().map(|row| text(row, 0)).transpose()?;
                        if previous.as_deref() != Some(action.digest.as_str()) {
                            tx.execute(
                                "INSERT INTO oci_tags (name, tag, digest, pushed_by, updated_at)
                                 VALUES (?, ?, ?, ?, ?)
                                 ON CONFLICT (name, tag) DO UPDATE SET digest = excluded.digest,
                                   pushed_by = excluded.pushed_by,
                                   updated_at = excluded.updated_at",
                                Some(vec![
                                    param_text(action.to.as_str()),
                                    param_text(action.tag.as_str()),
                                    param_text(action.digest.as_str()),
                                    param_text(action.pusher.as_str()),
                                    param_integer(now),
                                ]),
                            )
                            .await?;
                            let data = json!({
                                "image": image,
                                "name": action.to,
                                "tag": action.tag,
                                "digest": action.digest,
                                "previous": previous,
                                "pusher": action.pusher,
                                "promoted_from": from_image,
                            });
                            append(&tx, &source, "registry.tag.updated", data).await?;
                            appended = true;
                        }
                        Ok((PromoteOciImageReply::Promoted { previous }, appended))
                    })
                    .await?;
                if appended {
                    self.outbox.flush_later(&ctx, SubscriberSource::Forge);
                }
                Ok(reply)
            }
            .await;
            let outcome = match &result {
                Ok(PromoteOciImageReply::Promoted { .. }) => "ok",
                Ok(PromoteOciImageReply::Moved) => "moved",
                Err(_) => "error",
            };
            tartan_telemetry::metrics().record_oci_request("promote", outcome);
            result
        })
        .await
    }
}

impl Handler<MoveReleaseTag> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: MoveReleaseTag,
    ) -> Result<MoveReleaseTagReply> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", MoveReleaseTag::NAME, async move {
            let path = self.node(&ctx).await?.path.to_string();
            let source = self.source();
            let (reply, appended) =
                crate::sql::run_tx(ctx.sql(), "move_release_tag", move |tx| async move {
                    let ReleaseTag { image: name, tag } = &action.release;
                    let tagged = || vec![param_text(name.as_str()), param_text(tag.as_str())];
                    let last = tx
                        .execute(
                            "SELECT release_order FROM oci_release_tags WHERE name = ? AND tag = ?",
                            Some(tagged()),
                        )
                        .await?;
                    let last = last.rows.first().map(|row| integer(row, 0)).transpose()?;
                    if last.is_some_and(|last| last > action.order) {
                        return Ok((MoveReleaseTagReply::Late, false));
                    }
                    let mut missing = Vec::new();
                    let itself = (name.clone(), action.digest.clone());
                    for (image, digest) in action.images.iter().chain([&itself]) {
                        let held = tx
                            .execute(
                                "SELECT 1 FROM oci_manifests WHERE name = ? AND digest = ?",
                                Some(vec![
                                    param_text(image.as_str()),
                                    param_text(digest.as_str()),
                                ]),
                            )
                            .await?;
                        if held.rows.is_empty() {
                            missing.push(format!("{}@{digest}", full_name(&path, image)));
                        }
                    }
                    if !missing.is_empty() {
                        return Ok((MoveReleaseTagReply::Missing(missing), false));
                    }
                    tx.execute(
                        "INSERT INTO oci_release_tags (name, tag, release_order, attempt_id)
                         VALUES (?, ?, ?, ?)
                         ON CONFLICT (name, tag) DO UPDATE SET
                           release_order = excluded.release_order,
                           attempt_id = excluded.attempt_id",
                        Some(vec![
                            param_text(name.as_str()),
                            param_text(tag.as_str()),
                            param_integer(action.order),
                            param_text(action.attempt_id.as_str()),
                        ]),
                    )
                    .await?;
                    let before = tx
                        .execute(
                            "SELECT digest FROM oci_tags WHERE name = ? AND tag = ?",
                            Some(tagged()),
                        )
                        .await?;
                    let previous = before.rows.first().map(|row| text(row, 0)).transpose()?;
                    if previous.as_deref() == Some(action.digest.as_str()) {
                        return Ok((MoveReleaseTagReply::Moved { previous }, false));
                    }
                    let pusher = format!("ci:{}", action.attempt_id);
                    tx.execute(
                        "INSERT INTO oci_tags (name, tag, digest, pushed_by, updated_at)
                         VALUES (?, ?, ?, ?, ?)
                         ON CONFLICT (name, tag) DO UPDATE SET digest = excluded.digest,
                           pushed_by = excluded.pushed_by,
                           updated_at = excluded.updated_at",
                        Some(vec![
                            param_text(name.as_str()),
                            param_text(tag.as_str()),
                            param_text(action.digest.as_str()),
                            param_text(pusher.as_str()),
                            param_integer(now_ms()),
                        ]),
                    )
                    .await?;
                    let data = json!({
                        "image": full_name(&path, name),
                        "name": name,
                        "tag": tag,
                        "digest": action.digest,
                        "previous": previous,
                        "pusher": pusher,
                        "run_id": action.run_id,
                        "attempt_id": action.attempt_id,
                    });
                    append(&tx, &source, "registry.tag.updated", data).await?;
                    Ok((MoveReleaseTagReply::Moved { previous }, true))
                })
                .await?;
            if appended {
                self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            }
            Ok(reply)
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use object_store::PutPayload;
    use object_store::memory::InMemory;
    use object_store::path::Path;

    use super::*;

    fn put_digest(bytes: &[u8]) -> String {
        format!("sha256:{}", hex::encode(Sha256::digest(bytes)))
    }

    async fn store_blob(store: &InMemory, bytes: &[u8]) -> String {
        let digest = put_digest(bytes);
        let hex = digest.strip_prefix("sha256:").expect("sha256");
        store
            .put(
                &Path::from(format!("registry/blobs/sha256/{hex}")),
                PutPayload::from(bytes.to_vec()),
            )
            .await
            .expect("put");
        digest
    }

    #[test]
    fn image_names_follow_the_repository_path() {
        assert_eq!(full_name("acme/api", ""), "acme/api");
        assert_eq!(full_name("acme/api", "worker"), "acme/api/worker");
    }

    #[tokio::test]
    async fn collect_oci_references_only_returns_referenced_manifests_and_blobs() {
        let store = InMemory::new();
        let config_a = store_blob(&store, b"{}").await;
        let layer_a = store_blob(&store, b"layer-a").await;
        let unrelated_blob = store_blob(&store, b"secret-unrelated-blob").await;

        let manifest_a = serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {"digest": config_a, "size": 2},
            "layers": [{"digest": layer_a, "size": 7}],
        }))
        .expect("json");
        let manifest_a_digest = store_blob(&store, &manifest_a).await;

        let unrelated_manifest = serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {"digest": unrelated_blob, "size": 21},
            "layers": [],
        }))
        .expect("json");
        let unrelated_manifest_digest = store_blob(&store, &unrelated_manifest).await;

        let (manifests, blobs) = collect_oci_references(&store, &manifest_a_digest)
            .await
            .expect("collect");
        assert_eq!(manifests, BTreeSet::from([manifest_a_digest.clone()]));
        assert_eq!(blobs, BTreeSet::from([config_a.clone(), layer_a.clone()]));
        assert!(!manifests.contains(&unrelated_manifest_digest));
        assert!(!blobs.contains(&unrelated_blob));

        // Multi-arch index collects root index, child manifests, and their blobs only.
        let config_b = store_blob(&store, b"{\"arch\":\"arm64\"}").await;
        let layer_b = store_blob(&store, b"layer-b").await;
        let manifest_b = serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "config": {"digest": config_b, "size": 16},
            "layers": [{"digest": layer_b, "size": 7}],
        }))
        .expect("json");
        let manifest_b_digest = store_blob(&store, &manifest_b).await;

        let index = serde_json::to_vec(&json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.index.v1+json",
            "manifests": [
                {"digest": manifest_a_digest, "size": manifest_a.len()},
                {"digest": manifest_b_digest, "size": manifest_b.len()},
            ],
        }))
        .expect("json");
        let index_digest = store_blob(&store, &index).await;

        let (manifests, blobs) = collect_oci_references(&store, &index_digest)
            .await
            .expect("collect index");
        assert_eq!(
            manifests,
            BTreeSet::from([index_digest, manifest_a_digest, manifest_b_digest])
        );
        assert_eq!(
            blobs,
            BTreeSet::from([config_a, layer_a, config_b, layer_b])
        );
        assert!(!manifests.contains(&unrelated_manifest_digest));
        assert!(!blobs.contains(&unrelated_blob));
    }

    #[tokio::test]
    async fn collect_oci_references_rejects_digest_mismatch() {
        let store = InMemory::new();
        let fake_digest = put_digest(b"expected");
        let hex = fake_digest.strip_prefix("sha256:").expect("sha256");
        store
            .put(
                &Path::from(format!("registry/blobs/sha256/{hex}")),
                PutPayload::from_static(b"tampered"),
            )
            .await
            .expect("put");
        assert!(collect_oci_references(&store, &fake_digest).await.is_err());
    }
}
