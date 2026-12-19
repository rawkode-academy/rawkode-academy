//! The actor types and what they share.

pub(crate) mod ci;
pub(crate) mod extension;
pub(crate) mod forge;
pub(crate) mod group;
pub(crate) mod identity;
pub(crate) mod inbox;
pub(crate) mod installations;
#[cfg(feature = "legacy-org-seed")]
pub(crate) mod legacy;
pub(crate) mod oci;
pub(crate) mod projects;
pub(crate) mod repo;
pub(crate) mod revisions;
pub(crate) mod signing;
pub(crate) mod subscriber;

use std::future::Future;
use std::time::Instant;

use anyhow::Result;
use rivetkit::SqliteDb;
use tracing::Instrument as _;

/// The registered name of the [`ci::CiControl`] actor type.
pub(crate) const CI_CONTROL: &str = "ci_control";
/// The registered name of the [`ci::CiLedger`] actor type.
pub(crate) const CI_LEDGER: &str = "ci_ledger";
/// The registered name of the [`extension::Extension`] actor type.
pub(crate) const EXTENSION: &str = "extension";
/// The registered name of the [`forge::Forge`] actor type.
pub(crate) const FORGE: &str = "forge";
/// The registered name of the [`identity::Identity`] actor type.
pub(crate) const IDENTITY: &str = tartan_identity_api::ACTOR_NAME;
/// The registered name of the [`inbox::Inbox`] actor type.
pub(crate) const INBOX: &str = "inbox";
/// The registered name of the [`group::Group`] actor type. It is still `org`, so a group
/// migrated from an org is the same Rivet actor (design D1).
pub(crate) const GROUP: &str = "org";
/// The registered name of the [`repo::Repo`] actor type.
pub(crate) const REPO: &str = "repo";
/// The registered name of the [`subscriber::Subscriber`] actor type.
pub(crate) const SUBSCRIBER: &str = "subscriber";

/// Stops an actor for good and drops its state (spec forge-tree, *Deleting*). Sent last, once
/// nothing refers to the actor any more; its answer can be lost as the actor stops, so a sender
/// does not wait on it to succeed.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Destroy {}

impl rivetkit::prelude::Action for Destroy {
    type Output = ();

    const NAME: &'static str = "destroy";
}

/// Sends [`Destroy`] to an actor that may be gone already: a failure is logged, never returned,
/// because the actor stopping can lose the answer.
pub(crate) async fn destroy_quietly<A>(
    handle: Result<rivetkit::TypedActorHandle<A>>,
    what: &str,
    id: &str,
) where
    A: rivetkit::prelude::Actor + rivetkit::Handler<Destroy>,
{
    let sent = match handle {
        Ok(handle) => handle.send(Destroy {}).await,
        Err(error) => Err(error),
    };
    if let Err(error) = sent {
        tracing::warn!(%what, %id, %error, "could not destroy a deleted actor; its state stays");
    }
}

/// Runs each `;`-separated statement of `schema` atomically inside a single transaction so a
/// partial failure never leaves half-created tables or indexes behind.
pub(crate) async fn apply_schema(db: &SqliteDb, schema: &str) -> Result<()> {
    let statements: Vec<String> = schema
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if statements.is_empty() {
        return Ok(());
    }
    crate::sql::run_tx(db, "apply_schema", move |tx| async move {
        for statement in &statements {
            tx.execute(statement, None).await?;
        }
        Ok(())
    })
    .await?;
    if schema == crate::event_log::EVENT_LOG_SCHEMA {
        add_column(db, "_tartan_events", "traceparent", "TEXT").await?;
        add_column(db, "_tartan_events", "tracestate", "TEXT").await?;
    }
    Ok(())
}

/// Whether `name` is a safe ASCII SQL identifier (`[A-Za-z_][A-Za-z0-9_]*`).
fn is_sql_identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Whether `declaration` is a safe column type/default clause for `ALTER TABLE ... ADD COLUMN`.
fn is_safe_column_declaration(declaration: &str) -> bool {
    let trimmed = declaration.trim();
    !trimmed.is_empty()
        && !trimmed.contains(';')
        && !trimmed.contains("--")
        && !trimmed.contains("/*")
        && !trimmed.contains("*/")
        && !trimmed.chars().any(char::is_control)
}

tokio::task_local! {
    static CURRENT_ACTOR: &'static str;
}

/// Returns the actor type name for the currently executing [`trace_actor_rpc`] span, or
/// `"unknown"` when called outside an instrumented actor RPC (such as startup hooks).
pub(crate) fn current_actor() -> &'static str {
    CURRENT_ACTOR.try_with(|actor| *actor).unwrap_or("unknown")
}

/// Binds `actor` to the task-local actor context while `fut` runs (for actor lifecycle hooks that
/// execute SQLite transactions outside an RPC handler).
#[allow(dead_code)]
pub(crate) async fn with_actor_scope<T>(actor: &'static str, fut: impl Future<Output = T>) -> T {
    CURRENT_ACTOR.scope(actor, fut).await
}

/// Executes an actor RPC handler inside a structured span, binds the actor name for nested SQLite
/// transaction telemetry, and records `tartan.actor.rpc.duration` and `tartan.actor.rpc.errors`.
pub(crate) async fn trace_actor_rpc<T>(
    actor: &'static str,
    action: &'static str,
    fut: impl Future<Output = Result<T>>,
) -> Result<T> {
    let started = Instant::now();
    let span = tracing::info_span!(
        "actor.rpc",
        actor,
        action,
        otel.status_code = tracing::field::Empty,
    );
    let result = CURRENT_ACTOR
        .scope(actor, fut.instrument(span.clone()))
        .await;
    if result.is_err() {
        span.record("otel.status_code", "ERROR");
    }
    tartan_telemetry::metrics().record_actor_rpc(actor, action, started.elapsed(), result.is_ok());
    result
}

/// Adds column `column` (`declaration` as `ALTER TABLE … ADD COLUMN` takes it) to `table` when
/// the table exists without it: a column added to a table after actors made it.
pub(crate) async fn add_column(
    db: &SqliteDb,
    table: &str,
    column: &str,
    declaration: &str,
) -> Result<()> {
    anyhow::ensure!(
        is_sql_identifier(table),
        "invalid SQL table identifier {table:?}"
    );
    anyhow::ensure!(
        is_sql_identifier(column),
        "invalid SQL column identifier {column:?}"
    );
    anyhow::ensure!(
        is_safe_column_declaration(declaration),
        "invalid SQL column declaration {declaration:?}"
    );
    let table = table.to_owned();
    let column = column.to_owned();
    let declaration = declaration.to_owned();
    crate::sql::run_tx(db, "add_column", move |tx| async move {
        let columns = tx
            .execute(&format!("PRAGMA table_info(\"{table}\")"), None)
            .await?;
        if columns.rows.is_empty() {
            return Ok(());
        }
        let present = columns
            .rows
            .iter()
            .any(|row| crate::sql::text(row, 1).is_ok_and(|name| name == column));
        if !present {
            tx.execute(
                &format!("ALTER TABLE \"{table}\" ADD COLUMN \"{column}\" {declaration}"),
                None,
            )
            .await?;
        }
        Ok(())
    })
    .await
}

/// Whether the actor's database has a table named `name`.
pub(crate) async fn table_exists(db: &SqliteDb, name: &str) -> Result<bool> {
    let result = db
        .query(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
            Some(vec![crate::sql::param_text(name)]),
        )
        .await?;
    Ok(!result.rows.is_empty())
}

/// Declares an actor's action set, adding [`legacy::LegacySeed`] in builds with the
/// `legacy-org-seed` test-support feature, so release builds cannot seed an org-based forge.
macro_rules! action_set {
    ($name:ident = [$($action:ty),+ $(,)?]) => {
        #[cfg(feature = "legacy-org-seed")]
        pub(crate) type $name = ($($action,)+ crate::actors::legacy::LegacySeed,);
        #[cfg(not(feature = "legacy-org-seed"))]
        pub(crate) type $name = ($($action,)+);
    };
}
pub(crate) use action_set;

/// The first segment of the actor's key, which every Tartan actor is addressed by.
pub(crate) fn key_id(key: &rivetkit::ActorKey) -> Result<String> {
    match key.first() {
        Some(rivetkit::ActorKeySegment::String(id)) => Ok(id.clone()),
        other => Err(anyhow::anyhow!(
            "expected a string actor key, got {other:?}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{is_safe_column_declaration, is_sql_identifier};

    #[test]
    fn validates_sql_identifiers_and_declarations() {
        assert!(is_sql_identifier("projects"));
        assert!(is_sql_identifier("_tartan_events"));
        assert!(!is_sql_identifier(""));
        assert!(!is_sql_identifier("1table"));
        assert!(!is_sql_identifier("projects; DROP TABLE x"));
        assert!(!is_sql_identifier("a\"b"));

        assert!(is_safe_column_declaration("TEXT NOT NULL DEFAULT ''"));
        assert!(!is_safe_column_declaration(""));
        assert!(!is_safe_column_declaration("TEXT; DROP TABLE projects"));
        assert!(!is_safe_column_declaration("TEXT -- comment"));
        assert!(!is_safe_column_declaration("TEXT /* block */"));
    }
}
