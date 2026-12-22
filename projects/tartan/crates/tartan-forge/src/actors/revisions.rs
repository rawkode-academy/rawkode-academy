//! The revisions of a Jujutsu change: every commit the forge has seen pushed that carries the
//! change's `change-id` header. Jujutsu keeps a change's evolution in its own operation log,
//! which a push does not carry, so the forge records each revision as it first sees it. The
//! signature walk already reads every new commit of every branch and tag update, so it hands
//! the commits it read here.

use std::sync::Arc;

use anyhow::Result;
use rivetkit::Handler;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};

use crate::actors::repo::Repo;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::git_objects::{ObjectKind, RawObject, change_id_header};
use crate::sql::{integer, now_ms, param_integer, param_text, text};

/// `change_revisions` holds one row per commit of a change, first sighting wins.
pub(crate) const REVISIONS_SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS change_revisions (
        change_id TEXT NOT NULL,
        oid TEXT NOT NULL,
        seq INTEGER NOT NULL,
        ref_name TEXT NOT NULL,
        seen_at INTEGER NOT NULL,
        PRIMARY KEY (change_id, oid)
    );
";

/// At most this many revisions are answered for one change, the newest ones.
pub(crate) const REVISIONS_MAX: i64 = 100;

/// One revision of a change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    /// The commit id.
    pub sha: String,
    /// The Git host's log sequence of the push that first carried it.
    pub seq: i64,
    /// The ref that push updated.
    pub ref_name: String,
    /// When the forge first saw it (milliseconds since the epoch).
    pub seen_at: i64,
}

/// A change's revisions, oldest first; empty for a change the forge has not seen.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangeRevisions {
    /// The change id, in Jujutsu's reverse-hex alphabet (`k`–`z`).
    pub change_id: String,
}

impl Action for ChangeRevisions {
    type Output = Vec<Revision>;

    const NAME: &'static str = "changeRevisions";
}

/// Whether `text` is a full change id: 32 letters from `k` to `z`.
pub fn is_change_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| (b'k'..=b'z').contains(&b))
}

/// The `(change id, commit id)` pairs among `objects`.
pub(crate) fn revisions_in(objects: &[RawObject]) -> Vec<(String, String)> {
    objects
        .iter()
        .filter(|raw| raw.kind == ObjectKind::Commit)
        .filter_map(|raw| change_id_header(&raw.bytes).map(|change| (change, raw.oid.clone())))
        .collect()
}

impl Repo {
    /// Records the revisions among the commits one ref update brought. A commit already
    /// recorded keeps its first sighting.
    pub(crate) async fn record_revisions(
        &self,
        ctx: &Ctx<Self>,
        seq: i64,
        ref_name: &str,
        objects: &[RawObject],
    ) -> Result<()> {
        let found = revisions_in(objects);
        if found.is_empty() {
            return Ok(());
        }
        let ref_name = ref_name.to_owned();
        let seen_at = now_ms();
        crate::sql::run_tx(ctx.sql(), "record_revisions", move |tx| async move {
            let rows = found
                .into_iter()
                .map(|(change, oid)| {
                    vec![
                        param_text(change),
                        param_text(oid),
                        param_integer(seq),
                        param_text(ref_name.as_str()),
                        param_integer(seen_at),
                    ]
                })
                .collect();
            crate::sql::insert_rows(
                &tx,
                "INSERT OR IGNORE INTO change_revisions
                   (change_id, oid, seq, ref_name, seen_at) VALUES",
                rows,
            )
            .await
        })
        .await
    }
}

impl Handler<ChangeRevisions> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: ChangeRevisions,
    ) -> Result<Vec<Revision>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ChangeRevisions::NAME, async move {
            let rows = ctx
                .sql()
                .query(
                    "SELECT oid, seq, ref_name, seen_at FROM (
                       SELECT oid, seq, ref_name, seen_at FROM change_revisions WHERE change_id = ?
                       ORDER BY seq DESC, seen_at DESC, oid LIMIT ?
                     ) ORDER BY seq, seen_at, oid",
                    Some(vec![
                        param_text(action.change_id.as_str()),
                        param_integer(REVISIONS_MAX),
                    ]),
                )
                .await?;
            rows.rows
                .iter()
                .map(|row| {
                    Ok(Revision {
                        sha: text(row, 0)?,
                        seq: integer(row, 1)?,
                        ref_name: text(row, 2)?,
                        seen_at: integer(row, 3)?,
                    })
                })
                .collect()
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(oid: &str, change: Option<&str>) -> RawObject {
        let mut bytes = b"tree 4b825dc642cb6eb9a060e54bf8d69288fbee4904\n".to_vec();
        if let Some(change) = change {
            bytes.extend_from_slice(format!("change-id {change}\n").as_bytes());
        }
        bytes.extend_from_slice(b"\nmessage\n");
        RawObject {
            oid: oid.to_owned(),
            kind: ObjectKind::Commit,
            bytes,
        }
    }

    #[test]
    fn only_commits_with_a_change_id_are_revisions() {
        let change = "zzzzyyyyxxxxwwwwvvvvuuuuttttssss";
        let objects = vec![
            commit("a1", Some(change)),
            commit("b2", None),
            RawObject {
                oid: "c3".into(),
                kind: ObjectKind::Tag,
                bytes: format!("change-id {change}\n").into_bytes(),
            },
        ];
        assert_eq!(
            revisions_in(&objects),
            vec![(change.to_owned(), "a1".to_owned())]
        );
    }

    #[test]
    fn change_ids_are_32_reverse_hex_letters() {
        assert!(is_change_id("zzzzyyyyxxxxwwwwvvvvuuuuttttssss"));
        assert!(!is_change_id("zzzzyyyy"));
        assert!(!is_change_id("abcdyyyyxxxxwwwwvvvvuuuuttttssss"));
        assert!(!is_change_id("ZZZZYYYYXXXXWWWWVVVVUUUUTTTTSSSS"));
    }
}
