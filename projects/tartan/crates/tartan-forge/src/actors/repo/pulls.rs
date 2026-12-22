//! A draft is a snapshot. One branch pair can have only one open draft.
use super::*;
use crate::actors::{CallerSpan, trace_actor_rpc};
use crate::sql::integer;

/// Immutable fields of a draft, including both tips as resolved by the gateway.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    /// Account that opened the draft.
    pub author: String,
    /// Summary.
    pub title: String,
    /// Plain description.
    pub body: String,
    /// Target branch.
    pub base: String,
    /// Proposed branch in this repository.
    pub head: String,
    /// Target tip.
    pub base_sha: String,
    /// Proposed tip.
    pub head_sha: String,
}

/// Create or find a draft for these branches.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenDraft(pub Draft);

impl Action for OpenDraft {
    type Output = (i64, Draft, bool);
    const NAME: &'static str = "openDraft";
}

impl Handler<OpenDraft> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        OpenDraft(draft): OpenDraft,
    ) -> Result<(i64, Draft, bool)> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", OpenDraft::NAME, async move {
            let source = self.source();
            let result = crate::sql::run_tx(ctx.sql(), "open_draft", move |tx| async move {
                insert(&tx, &source, draft).await
            })
            .await?;
            if result.2 {
                self.outbox.flush_later(&ctx, SubscriberSource::Forge);
            }
            Ok(result)
        })
        .await
    }
}

async fn insert(
    tx: &rivetkit::SqliteTransaction,
    source: &str,
    draft: Draft,
) -> Result<(i64, Draft, bool)> {
    let pair = vec![param_text(&draft.base), param_text(&draft.head)];
    let mut values = pair.clone();
    values.push(param_text(serde_json::to_string(&draft)?));
    let inserted = tx
        .execute(
            "INSERT INTO draft_pulls(base,head,draft) VALUES (?,?,?)
                 ON CONFLICT(base,head) DO NOTHING",
            Some(values),
        )
        .await?
        .changes
        == 1;
    let rows = tx
        .execute(
            "SELECT number,draft FROM draft_pulls WHERE base=? AND head=?",
            Some(pair),
        )
        .await?;
    let row = rows
        .rows
        .first()
        .ok_or_else(|| anyhow::anyhow!("draft missing after insert"))?;
    let number = integer(row, 0)?;
    announce(tx, source).await?;
    Ok((
        number,
        serde_json::from_str::<Draft>(&text(row, 1)?)?,
        inserted,
    ))
}

/// Appends `pull.drafted` for every draft whose whole content is not in the log yet, oldest
/// first, so that a pull request extension takes them over with their numbers. Drafts from
/// before the event carried it are appended again, with the time they were opened.
async fn announce(tx: &rivetkit::SqliteTransaction, source: &str) -> Result<()> {
    let drafts = tx
        .execute(
            "SELECT number, draft,
                    (SELECT MIN(at_ms) FROM _tartan_events
                     WHERE type='pull.drafted' AND json_extract(data,'$.number')=number)
             FROM draft_pulls WHERE announced IS NULL ORDER BY number",
            None,
        )
        .await?;
    for row in &drafts.rows {
        let mut event: serde_json::Value = serde_json::from_str(&text(row, 1)?)?;
        event["number"] = json!(integer(row, 0)?);
        if let Ok(opened_ms) = integer(row, 2) {
            event["opened_ms"] = json!(opened_ms);
        }
        append(tx, source, "pull.drafted", event).await?;
    }
    if !drafts.rows.is_empty() {
        tx.execute(
            "UPDATE draft_pulls SET announced=1 WHERE announced IS NULL",
            None,
        )
        .await?;
    }
    Ok(())
}

impl Repo {
    /// Announces the drafts opened before `pull.drafted` carried their content.
    pub(super) async fn announce_drafts(&self, ctx: &Ctx<Self>) -> Result<()> {
        let source = self.source();
        crate::sql::run_tx(ctx.sql(), "announce_drafts", move |tx| async move {
            announce(&tx, &source).await
        })
        .await
    }
}

/// Look up a draft by its repository-local number.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReadDraft(pub i64);

impl Action for ReadDraft {
    type Output = Option<Draft>;
    const NAME: &'static str = "readDraft";
}

impl Handler<ReadDraft> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        ReadDraft(number): ReadDraft,
    ) -> Result<Option<Draft>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ReadDraft::NAME, async move {
            let rows = ctx
                .sql()
                .query(
                    "SELECT draft FROM draft_pulls WHERE number=?",
                    Some(vec![param_integer(number)]),
                )
                .await?;
            rows.rows
                .first()
                .map(|row| Ok(serde_json::from_str(&text(row, 0)?)?))
                .transpose()
        })
        .await
    }
}

/// The most drafts one [`ListDrafts`] answers.
pub const DRAFTS_PAGE_MAX: i64 = 100;

/// A page of drafts, newest first: those numbered below `before`, at most `n` of them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ListDrafts {
    /// Only drafts numbered below this; all when `None`.
    pub before: Option<i64>,
    /// How many to answer, capped at [`DRAFTS_PAGE_MAX`].
    pub n: i64,
}

impl Action for ListDrafts {
    type Output = Vec<(i64, Draft)>;
    const NAME: &'static str = "listDrafts";
}

impl Handler<ListDrafts> for Repo {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        ListDrafts { before, n }: ListDrafts,
    ) -> Result<Vec<(i64, Draft)>> {
        let caller = CallerSpan::of(&ctx);
        trace_actor_rpc(caller, "repo", ListDrafts::NAME, async move {
            let rows = ctx
                .sql()
                .query(
                    "SELECT number,draft FROM draft_pulls WHERE number<? ORDER BY number DESC LIMIT ?",
                    Some(vec![
                        param_integer(before.unwrap_or(i64::MAX)),
                        param_integer(n.clamp(1, DRAFTS_PAGE_MAX)),
                    ]),
                )
                .await?;
            rows.rows
                .iter()
                .map(|row| Ok((integer(row, 0)?, serde_json::from_str(&text(row, 1)?)?)))
                .collect()
        })
        .await
    }
}
