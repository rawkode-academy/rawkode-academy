use anyhow::{Context, Result, bail};

use crate::sql::validate_migration_script;
use crate::{SqlBackend, SqlValue};

/// Applies, in order, each migration not applied before, recording each by name in the host's
/// `_tartan_migrations` table. Migration names must stay stable across package versions.
///
/// Every statement in each migration script is validated through the extension SQL guard and
/// executed individually rather than via raw `exec_script`.
pub async fn apply_migrations(sql: &dyn SqlBackend, migrations: &[(String, String)]) -> Result<()> {
    sql.exec(
        "CREATE TABLE IF NOT EXISTS _tartan_migrations (name TEXT PRIMARY KEY, applied_at_ms INTEGER NOT NULL)",
        Vec::new(),
    )
    .await?;
    let applied = sql
        .exec("SELECT name FROM _tartan_migrations", Vec::new())
        .await?;
    let mut new = Vec::new();
    for (name, script) in migrations {
        if applied
            .values
            .iter()
            .any(|row| matches!(row.first(), Some(SqlValue::Text(applied)) if applied == name))
        {
            continue;
        }
        let statements = match validate_migration_script(script) {
            Ok(statements) => statements,
            Err(reason) => bail!("migration {name}: {reason}"),
        };
        for statement in statements {
            sql.exec(&statement, Vec::new())
                .await
                .with_context(|| format!("migration {name}"))?;
        }
        new.push(name);
    }
    if !new.is_empty() {
        sql.exec(
            "INSERT INTO _tartan_migrations (name, applied_at_ms) SELECT value, ? FROM json_each(?)",
            vec![
                SqlValue::Integer(crate::host_state::now_ms()),
                SqlValue::Text(serde_json::to_string(&new)?),
            ],
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use anyhow::Result;
    use async_trait::async_trait;

    use super::apply_migrations;
    use crate::{SqlBackend, SqlRows, SqlValue};

    struct Memory(Mutex<rusqlite::Connection>);

    impl Memory {
        fn new() -> Self {
            Self(Mutex::new(
                rusqlite::Connection::open_in_memory().expect("open SQLite"),
            ))
        }
    }

    #[async_trait]
    impl SqlBackend for Memory {
        async fn exec(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
            let conn = self.0.lock().expect("never poisoned");
            let mut stmt = conn.prepare(query)?;
            let params: Vec<rusqlite::types::Value> = params
                .into_iter()
                .map(|v| match v {
                    SqlValue::Null => rusqlite::types::Value::Null,
                    SqlValue::Integer(i) => rusqlite::types::Value::Integer(i),
                    SqlValue::Real(f) => rusqlite::types::Value::Real(f),
                    SqlValue::Text(s) => rusqlite::types::Value::Text(s),
                    SqlValue::Blob(b) => rusqlite::types::Value::Blob(b),
                })
                .collect();
            let width = stmt.column_count();
            let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
            let mut values = Vec::new();
            while let Some(row) = rows.next()? {
                let mut out = Vec::with_capacity(width);
                for i in 0..width {
                    out.push(SqlValue::Text(row.get(i)?));
                }
                values.push(out);
            }
            Ok(SqlRows {
                columns: Vec::new(),
                values,
                rows_written: 0,
            })
        }

        async fn exec_read_only(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
            self.exec(query, params).await
        }

        async fn exec_script(&self, _script: &str) -> Result<()> {
            panic!("apply_migrations must not call raw exec_script");
        }
    }

    #[tokio::test]
    async fn rejects_malicious_migration_before_running_any_statement() {
        let db = Memory::new();
        for (name, script) in [
            (
                "0001_pragma.sql",
                "CREATE TABLE t (x INT); PRAGMA query_only = 0;",
            ),
            (
                "0001_attach.sql",
                "CREATE TABLE t (x INT); ATTACH ':memory:' AS a;",
            ),
            ("0001_detach.sql", "DETACH a;"),
            ("0001_vacuum.sql", "VACUUM;"),
            (
                "0001_host.sql",
                "CREATE TABLE t (x INT); DELETE FROM _tartan_migrations;",
            ),
            (
                "0001_view.sql",
                "CREATE VIEW v AS SELECT * FROM _tartan_kv;",
            ),
            (
                "0001_trigger.sql",
                "CREATE TABLE t (x INT); CREATE TRIGGER tr AFTER INSERT ON t BEGIN DELETE FROM _tartan_kv; END;",
            ),
        ] {
            let err = apply_migrations(&db, &[(name.to_owned(), script.to_owned())])
                .await
                .expect_err(name);
            assert!(err.to_string().contains(name), "{err}");
        }
        // None of the refused migrations created table `t`.
        let conn = db.0.lock().expect("lock");
        let exists: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 't'",
                [],
                |row| row.get(0),
            )
            .expect("query");
        assert_eq!(exists, 0);
    }

    #[tokio::test]
    async fn applies_valid_migration_statements_individually() {
        let db = Memory::new();
        let migrations = vec![(
            "0001_init.sql".to_owned(),
            "-- init\nCREATE TABLE items (id INTEGER PRIMARY KEY);\nCREATE INDEX items_idx ON items(id);\n"
                .to_owned(),
        )];
        apply_migrations(&db, &migrations).await.expect("apply");
        // Idempotent on second run.
        apply_migrations(&db, &migrations)
            .await
            .expect("apply again");
    }
}
