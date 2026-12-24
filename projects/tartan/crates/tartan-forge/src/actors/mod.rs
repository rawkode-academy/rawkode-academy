//! The actor types and what they share.

pub(crate) mod ci;
pub(crate) mod extension;
pub(crate) mod forge;
pub(crate) mod group;
pub(crate) mod identity;
pub(crate) mod inbox;
pub(crate) mod installations;
pub(crate) mod issue_keys;
#[cfg(feature = "legacy-org-seed")]
pub(crate) mod legacy;
pub(crate) mod oci;
pub(crate) mod projects;
pub(crate) mod repo;
pub(crate) mod repo_access;
pub(crate) mod revisions;
pub(crate) mod signing;
pub(crate) mod subscriber;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use anyhow::Result;
use rivetkit::SqliteDb;
use rivetkit::prelude::Actor;
use sha2::{Digest, Sha256};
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
    handle: Result<crate::clients::TypedActorHandle<A>>,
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

/// One step of setting up an actor's tables.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Setup {
    /// Creates the tables that do not exist, see [`apply_schema`].
    Schema(&'static str),
    /// Adds a column that [`Setup::Schema`] has to a table made without it.
    Column {
        table: &'static str,
        column: &'static str,
        declaration: &'static str,
    },
}

/// The columns of an actor's own tables, by table.
type Columns = BTreeMap<String, BTreeSet<String>>;

/// Sets up an actor's tables, unless these same steps did so before. An actor starts whenever it
/// is needed and every statement is a call to the engine, so a start that changes nothing costs
/// one, and one that does costs the same few however many tables there are. The table that marks
/// the steps done is named after them, so changed steps run again.
pub(crate) async fn set_up(db: &SqliteDb, steps: &'static [Setup]) -> Result<()> {
    let digest = Sha256::digest(format!("{steps:?}"));
    let marker = format!("{MARKER}{}", hex::encode(&digest[..8]));
    let made = db
        .query(
            "SELECT name FROM sqlite_master WHERE type = 'table' AND name GLOB '_tartan_*'",
            None,
        )
        .await?;
    let made = made
        .rows
        .iter()
        .map(|row| crate::sql::text(row, 0))
        .collect::<Result<BTreeSet<_>>>()?;
    if made.contains(&marker) {
        return Ok(());
    }
    crate::sql::run_tx(db, "set_up", move |tx| async move {
        let mut columns = Columns::new();
        if !made.is_empty() {
            let found = tx.execute(COLUMNS_SQL, None).await?;
            for row in &found.rows {
                columns
                    .entry(crate::sql::text(row, 0)?)
                    .or_default()
                    .insert(crate::sql::text(row, 1)?);
            }
        }
        tx.exec(setup_sql(steps, &columns, &marker)?).await?;
        Ok(())
    })
    .await
}

/// How the tables that mark steps done begin.
const MARKER: &str = "_tartan_schema_";

const COLUMNS_SQL: &str = "
    SELECT made.name, field.name
    FROM sqlite_master AS made JOIN pragma_table_info(made.name) AS field
    WHERE made.type = 'table' AND made.name GLOB '_tartan_*'";

/// The statements of `steps` for a database that has `columns`, and those that mark them done as
/// `marker`. A table that does not exist yet is created with all of its columns.
fn setup_sql(steps: &[Setup], columns: &Columns, marker: &str) -> Result<String> {
    let mut script = String::new();
    for step in steps {
        match step {
            Setup::Schema(schema) => {
                script.push_str(schema.trim().trim_end_matches(';'));
                script.push_str(";\n");
            }
            Setup::Column {
                table,
                column,
                declaration,
            } => {
                check_column(table, column, declaration)?;
                if columns
                    .get(*table)
                    .is_some_and(|made| !made.contains(*column))
                {
                    script.push_str(&format!(
                        "ALTER TABLE \"{table}\" ADD COLUMN \"{column}\" {declaration};\n"
                    ));
                }
            }
        }
    }
    for old in columns.keys().filter(|table| table.starts_with(MARKER)) {
        script.push_str(&format!("DROP TABLE \"{old}\";\n"));
    }
    script.push_str(&format!(
        "CREATE TABLE \"{marker}\" (id INTEGER PRIMARY KEY);"
    ));
    Ok(script)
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

/// The trace contexts of the calls whose handlers have not begun, by connection. A call has a
/// connection of its own, and only the hook that opens it sees the call's headers.
static CALLERS: LazyLock<Mutex<HashMap<String, CallerSpan>>> = LazyLock::new(Mutex::default);

fn callers() -> MutexGuard<'static, HashMap<String, CallerSpan>> {
    CALLERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The span that called an actor, which the handler's own span belongs under. The runtime traces
/// the call but doesn't tell the handler (rivetkit 3.1.4), so an actor notes its callers itself:
/// see [`note_callers`].
#[derive(Default)]
pub(crate) struct CallerSpan {
    traceparent: Option<String>,
    tracestate: Option<String>,
}

impl CallerSpan {
    /// The caller of the action that `ctx` was made for.
    pub(crate) fn of<A: Actor>(ctx: &rivetkit::Ctx<A>) -> Self {
        ctx.conn()
            .and_then(|conn| callers().remove(conn.id()))
            .unwrap_or_default()
    }

    pub(crate) fn note<A: Actor>(ctx: &rivetkit::Ctx<A>, conn: &rivetkit::ConnCtx<A>) {
        let header = |name| {
            let value = ctx.request()?.headers().get(name)?;
            Some(value.to_str().ok()?.to_owned())
        };
        let caller = Self {
            traceparent: header(tartan_telemetry::TRACEPARENT_HEADER),
            tracestate: header(tartan_telemetry::TRACESTATE_HEADER),
        };
        if caller.traceparent.is_some() {
            callers().insert(conn.id().to_owned(), caller);
        }
    }

    /// Forgets a call that never reached a handler, such as one for an unknown action.
    pub(crate) fn forget<A: Actor>(conn: &rivetkit::ConnCtx<A>) {
        callers().remove(conn.id());
    }
}

/// An actor's connection hooks, which note the caller of each action for [`CallerSpan::of`]. They are
/// written as `async_trait` would leave them, because it can't see into a macro.
macro_rules! note_callers {
    () => {
        fn on_connect<'async_trait>(
            self: std::sync::Arc<Self>,
            ctx: rivetkit::Ctx<Self>,
            conn: rivetkit::ConnCtx<Self>,
        ) -> crate::actors::HookFuture<'async_trait, anyhow::Result<()>>
        where
            Self: 'async_trait,
        {
            crate::actors::CallerSpan::note(&ctx, &conn);
            Box::pin(std::future::ready(Ok(())))
        }

        fn on_disconnect<'async_trait>(
            self: std::sync::Arc<Self>,
            _ctx: rivetkit::Ctx<Self>,
            conn: rivetkit::ConnCtx<Self>,
        ) -> crate::actors::HookFuture<'async_trait, ()>
        where
            Self: 'async_trait,
        {
            crate::actors::CallerSpan::forget(&conn);
            Box::pin(std::future::ready(()))
        }
    };
}
pub(crate) use note_callers;

pub(crate) type HookFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Executes an actor RPC handler inside a structured span, binds the actor name for nested SQLite
/// transaction telemetry, and records `tartan.actor.rpc.duration` and `tartan.actor.rpc.errors`.
pub(crate) async fn trace_actor_rpc<T>(
    caller: CallerSpan,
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
    tartan_telemetry::set_parent_from_traceparent(
        &span,
        caller.traceparent.as_deref(),
        caller.tracestate.as_deref(),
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

fn check_column(table: &str, column: &str, declaration: &str) -> Result<()> {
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
    Ok(())
}

/// Adds column `column` (`declaration` as `ALTER TABLE … ADD COLUMN` takes it) to `table` when
/// the table exists without it: a column added to a table after actors made it.
pub(crate) async fn add_column(
    db: &SqliteDb,
    table: &str,
    column: &str,
    declaration: &str,
) -> Result<()> {
    check_column(table, column, declaration)?;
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
    use super::{
        COLUMNS_SQL, Columns, Setup, is_safe_column_declaration, is_sql_identifier, setup_sql,
    };

    fn columns(db: &rusqlite::Connection) -> Columns {
        let mut found = Columns::new();
        let mut query = db.prepare(COLUMNS_SQL).expect("valid SQL");
        let mut rows = query.query([]).expect("columns");
        while let Some(row) = rows.next().expect("a row") {
            let table = found.entry(row.get(0).expect("a table")).or_default();
            table.insert(row.get(1).expect("a column"));
        }
        found
    }

    #[test]
    fn a_new_and_an_old_database_end_up_with_the_same_columns() {
        const STEPS: &[Setup] = &[
            Setup::Column {
                table: "_tartan_things",
                column: "size",
                declaration: "INTEGER NOT NULL DEFAULT 0",
            },
            Setup::Schema(
                "CREATE TABLE IF NOT EXISTS _tartan_things (
                     id TEXT PRIMARY KEY, size INTEGER NOT NULL DEFAULT 0);
                 CREATE INDEX IF NOT EXISTS _tartan_sizes ON _tartan_things (size);",
            ),
        ];
        let set_up = |db: &rusqlite::Connection, marker| {
            let script = setup_sql(STEPS, &columns(db), marker).expect("valid steps");
            db.execute_batch(&script).expect("valid SQL");
            columns(db)
        };
        let new = rusqlite::Connection::open_in_memory().expect("open SQLite");
        let old = rusqlite::Connection::open_in_memory().expect("open SQLite");
        old.execute_batch(
            "CREATE TABLE _tartan_things (id TEXT PRIMARY KEY);
             CREATE TABLE _tartan_schema_1 (id INTEGER PRIMARY KEY);",
        )
        .expect("valid SQL");
        let made = set_up(&new, "_tartan_schema_2");
        assert_eq!(made["_tartan_things"].len(), 2);
        assert!(made.contains_key("_tartan_schema_2") && made.len() == 2);
        assert_eq!(set_up(&old, "_tartan_schema_2"), made);
    }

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
