//! [`TrustStore`] on an encrypted Turso database.

use std::collections::BTreeMap;
use std::path::Path;

use async_trait::async_trait;
use kist_core::crypto::{SymmetricKey, VerifyingKey};
use kist_core::encoding::{Bytes, hex};
use kist_core::ports::{TrustStore, VaultSnapshot};
use kist_core::vault::VaultRef;
use kist_core::{Error, Result};
use turso::Value;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pins (did TEXT PRIMARY KEY, root_key BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS item_high_water (
  vault TEXT NOT NULL, item TEXT NOT NULL, version INTEGER NOT NULL, digest BLOB NOT NULL,
  PRIMARY KEY (vault, item)
);
CREATE TABLE IF NOT EXISTS meta_high_water (vault TEXT PRIMARY KEY, seq INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS snapshots (vault TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS known_vaults (vault TEXT PRIMARY KEY);
";

fn db_err(e: impl std::fmt::Display) -> Error {
    Error::port("turso", e)
}

/// A [`TrustStore`] backed by Turso, encrypted with AEGIS-256.
pub struct TursoTrustStore {
    conn: turso::Connection,
    // Keeps the database open for the connection's lifetime.
    _db: turso::Database,
}

impl TursoTrustStore {
    /// Opens (or creates) the database at `path`, encrypted under `key`.
    pub async fn open(path: &Path, key: &SymmetricKey) -> Result<Self> {
        let db = turso::Builder::new_local(&path.to_string_lossy())
            .experimental_encryption(true)
            .with_encryption(turso::EncryptionOpts {
                cipher: "aegis256".into(),
                hexkey: hex(key.expose()),
            })
            .build()
            .await
            .map_err(db_err)?;
        let conn = db.connect().map_err(db_err)?;
        conn.execute_batch(SCHEMA).await.map_err(db_err)?;
        Ok(Self { conn, _db: db })
    }

    async fn rows(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Vec<Value>>> {
        let mut rows = self.conn.query(sql, params).await.map_err(db_err)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(db_err)? {
            let mut vals = Vec::with_capacity(row.column_count());
            for i in 0..row.column_count() {
                vals.push(row.get_value(i).map_err(db_err)?);
            }
            out.push(vals);
        }
        Ok(out)
    }

    async fn exec(&self, sql: &str, params: Vec<Value>) -> Result<()> {
        self.conn
            .execute(sql, params)
            .await
            .map(|_| ())
            .map_err(db_err)
    }
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

fn as_blob(v: &Value) -> Result<Vec<u8>> {
    match v {
        Value::Blob(b) => Ok(b.clone()),
        other => Err(Error::malformed(
            "trust store",
            format!("expected blob, got {other:?}"),
        )),
    }
}

fn as_int(v: &Value) -> Result<u64> {
    match v {
        Value::Integer(i) => u64::try_from(*i).map_err(|e| Error::malformed("trust store", e)),
        other => Err(Error::malformed(
            "trust store",
            format!("expected integer, got {other:?}"),
        )),
    }
}

fn as_text(v: &Value) -> Result<String> {
    match v {
        Value::Text(s) => Ok(s.clone()),
        other => Err(Error::malformed(
            "trust store",
            format!("expected text, got {other:?}"),
        )),
    }
}

fn int(n: u64) -> Result<Value> {
    i64::try_from(n)
        .map(Value::Integer)
        .map_err(|e| Error::malformed("trust store", e))
}

#[async_trait]
impl TrustStore for TursoTrustStore {
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>> {
        let rows = self
            .rows("SELECT root_key FROM pins WHERE did = ?1", vec![text(did)])
            .await?;
        rows.first()
            .map(|r| VerifyingKey::from_bytes(&Bytes(as_blob(&r[0])?)))
            .transpose()
    }

    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()> {
        self.exec(
            "INSERT INTO pins (did, root_key) VALUES (?1, ?2) ON CONFLICT (did) DO NOTHING",
            vec![text(did), Value::Blob(key.as_slice().to_vec())],
        )
        .await
    }

    async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, (u64, [u8; 32])>> {
        let rows = self
            .rows(
                "SELECT item, version, digest FROM item_high_water WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        rows.iter()
            .map(|r| {
                let digest: [u8; 32] = as_blob(&r[2])?
                    .try_into()
                    .map_err(|_| Error::malformed("trust store", "digest length"))?;
                Ok((as_text(&r[0])?, (as_int(&r[1])?, digest)))
            })
            .collect()
    }

    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, (u64, [u8; 32])>,
    ) -> Result<()> {
        for (item, (version, digest)) in marks {
            self.exec(
                "INSERT INTO item_high_water (vault, item, version, digest) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (vault, item) DO UPDATE SET version = excluded.version, digest = excluded.digest
                 WHERE excluded.version >= item_high_water.version",
                vec![text(vault.as_str()), text(item), int(*version)?, Value::Blob(digest.to_vec())],
            )
            .await?;
        }
        Ok(())
    }

    async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<u64>> {
        let rows = self
            .rows(
                "SELECT seq FROM meta_high_water WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        rows.first().map(|r| as_int(&r[0])).transpose()
    }

    async fn set_meta_high_water(&self, vault: &VaultRef, seq: u64) -> Result<()> {
        self.exec(
            "INSERT INTO meta_high_water (vault, seq) VALUES (?1, ?2)
             ON CONFLICT (vault) DO UPDATE SET seq = excluded.seq WHERE excluded.seq >= meta_high_water.seq",
            vec![text(vault.as_str()), int(seq)?],
        )
        .await
    }

    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()> {
        let body = serde_json::to_string(snapshot).map_err(|e| Error::malformed("snapshot", e))?;
        self.exec(
            "INSERT INTO snapshots (vault, body) VALUES (?1, ?2)
             ON CONFLICT (vault) DO UPDATE SET body = excluded.body",
            vec![text(snapshot.vault.as_str()), Value::Text(body)],
        )
        .await
    }

    async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>> {
        let rows = self
            .rows(
                "SELECT body FROM snapshots WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        rows.first()
            .map(|r| {
                serde_json::from_str(&as_text(&r[0])?).map_err(|e| Error::malformed("snapshot", e))
            })
            .transpose()
    }

    async fn remember_vault(&self, vault: &VaultRef) -> Result<()> {
        self.exec(
            "INSERT INTO known_vaults (vault) VALUES (?1) ON CONFLICT (vault) DO NOTHING",
            vec![text(vault.as_str())],
        )
        .await
    }

    async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        let rows = self
            .rows("SELECT vault FROM known_vaults ORDER BY vault", vec![])
            .await?;
        rows.iter()
            .map(|r| VaultRef::parse(&as_text(&r[0])?))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kist_core::crypto::{MlDsaKey, Signer as _};

    #[tokio::test]
    async fn persists_pins_and_high_water_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kist.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse("at:space/did:a/rawkode.academy.kist.vault/v").unwrap();
        let root = MlDsaKey::generate().verifying_key();
        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            store.pin_root("did:a", &root).await.unwrap();
            store
                .set_item_high_water(&vault, &BTreeMap::from([("i".to_owned(), (3, [7u8; 32]))]))
                .await
                .unwrap();
            // Lower marks never overwrite higher ones.
            store
                .set_item_high_water(&vault, &BTreeMap::from([("i".to_owned(), (2, [1u8; 32]))]))
                .await
                .unwrap();
            store.set_meta_high_water(&vault, 4).await.unwrap();
        }
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root));
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["i"],
            (3, [7u8; 32])
        );
        assert_eq!(store.meta_high_water(&vault).await.unwrap(), Some(4));

        let raw = std::fs::read(&path).unwrap();
        assert!(
            !raw.windows(5).any(|w| w == b"did:a"),
            "database must be encrypted at rest"
        );
        assert!(
            TursoTrustStore::open(&path, &SymmetricKey::generate())
                .await
                .is_err()
        );
    }
}
