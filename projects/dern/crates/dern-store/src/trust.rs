//! [`TrustStore`] on an encrypted Turso database.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use async_trait::async_trait;
use dern_core::cert::AccountRecords;
use dern_core::crypto::{SymmetricKey, VerifyingKey};
use dern_core::encoding::{Bytes, hex};
use dern_core::keys::DeviceId;
use dern_core::ports::{ItemMark, TrustStore, VaultSnapshot};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use turso::Value;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS pins (did TEXT PRIMARY KEY, root_key BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS item_marks (
  vault TEXT NOT NULL, item TEXT NOT NULL,
  version INTEGER NOT NULL, epoch INTEGER NOT NULL, digest BLOB NOT NULL,
  PRIMARY KEY (vault, item)
);
CREATE TABLE IF NOT EXISTS meta_heads (vault TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS revocations (did TEXT NOT NULL, device TEXT NOT NULL, PRIMARY KEY (did, device));
CREATE TABLE IF NOT EXISTS snapshots (vault TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS known_vaults (vault TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS accounts (did TEXT PRIMARY KEY, body TEXT NOT NULL);
";

fn db_err(e: impl std::fmt::Display) -> Error {
    Error::port("turso", e)
}

/// A [`TrustStore`] backed by Turso, encrypted with AEGIS-256.
pub struct TursoTrustStore {
    conn: turso::Connection,
    // One statement at a time: the engine may sync several vaults at once,
    // and they share this connection.
    busy: futures_util::lock::Mutex<()>,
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
        Ok(Self {
            conn,
            busy: futures_util::lock::Mutex::new(()),
            _db: db,
        })
    }

    /// Deletes the database at `path`, and its write-ahead log, if they
    /// exist. Call it before a device is set up: a device without an
    /// identity has no trust worth keeping, and a database left by an
    /// abandoned set-up is encrypted under a key that was never saved, so
    /// it could never be opened again.
    pub fn discard(path: &Path) -> Result<()> {
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        let mut shm = path.as_os_str().to_owned();
        shm.push("-shm");
        for file in [path.as_os_str().to_owned(), wal, shm] {
            match std::fs::remove_file(&file) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(Error::port("trust store", e)),
            }
        }
        Ok(())
    }

    async fn rows(&self, sql: &str, params: Vec<Value>) -> Result<Vec<Vec<Value>>> {
        let _busy = self.busy.lock().await;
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
        let _busy = self.busy.lock().await;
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

fn as_digest(v: &Value) -> Result<[u8; 32]> {
    as_blob(v)?
        .try_into()
        .map_err(|_| Error::malformed("trust store", "digest length"))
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

    async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>> {
        let rows = self
            .rows(
                "SELECT item, version, epoch, digest FROM item_marks WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        rows.iter()
            .map(|r| {
                Ok((
                    as_text(&r[0])?,
                    ItemMark {
                        version: as_int(&r[1])?,
                        epoch: as_int(&r[2])?,
                        digest: as_digest(&r[3])?,
                    },
                ))
            })
            .collect()
    }

    // The engine only ever raises marks; the store also refuses to lower a
    // version, as a second line of defence.
    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()> {
        for (item, m) in marks {
            self.exec(
                "INSERT INTO item_marks (vault, item, version, epoch, digest) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (vault, item) DO UPDATE
                 SET version = excluded.version, epoch = excluded.epoch, digest = excluded.digest
                 WHERE excluded.version >= item_marks.version",
                vec![
                    text(vault.as_str()),
                    text(item),
                    int(m.version)?,
                    int(m.epoch)?,
                    Value::Blob(m.digest.to_vec()),
                ],
            )
            .await?;
        }
        Ok(())
    }

    async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        let rows = self
            .rows(
                "SELECT seq, digest FROM meta_heads WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        rows.first()
            .map(|r| Ok((as_int(&r[0])?, as_digest(&r[1])?)))
            .transpose()
    }

    async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        self.exec(
            "INSERT INTO meta_heads (vault, seq, digest) VALUES (?1, ?2, ?3)
             ON CONFLICT (vault) DO UPDATE SET seq = excluded.seq, digest = excluded.digest
             WHERE excluded.seq >= meta_heads.seq",
            vec![
                text(vault.as_str()),
                int(head.0)?,
                Value::Blob(head.1.to_vec()),
            ],
        )
        .await
    }

    async fn revocations(&self, did: &str) -> Result<BTreeSet<DeviceId>> {
        let rows = self
            .rows(
                "SELECT device FROM revocations WHERE did = ?1",
                vec![text(did)],
            )
            .await?;
        rows.iter().map(|r| Ok(DeviceId(as_text(&r[0])?))).collect()
    }

    async fn remember_revocations(&self, did: &str, devices: &BTreeSet<DeviceId>) -> Result<()> {
        for d in devices {
            self.exec(
                "INSERT INTO revocations (did, device) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                vec![text(did), text(&d.0)],
            )
            .await?;
        }
        Ok(())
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

    async fn cache_account(&self, did: &str, records: &AccountRecords) -> Result<()> {
        let body = serde_json::to_string(records).map_err(|e| Error::malformed("account", e))?;
        self.exec(
            "INSERT INTO accounts (did, body) VALUES (?1, ?2)
             ON CONFLICT (did) DO UPDATE SET body = excluded.body",
            vec![text(did), Value::Text(body)],
        )
        .await
    }

    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>> {
        let rows = self
            .rows("SELECT body FROM accounts WHERE did = ?1", vec![text(did)])
            .await?;
        rows.first()
            .map(|r| {
                serde_json::from_str(&as_text(&r[0])?).map_err(|e| Error::malformed("account", e))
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
    use dern_core::crypto::{MlDsaKey, Signer as _};

    fn mark(version: u64, fill: u8) -> ItemMark {
        ItemMark {
            version,
            epoch: 1,
            digest: [fill; 32],
        }
    }

    #[tokio::test]
    async fn persists_pins_and_high_water_encrypted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse("at:space/did:a/academy.rawkode.dern.vault/v").unwrap();
        let root = MlDsaKey::generate().verifying_key();
        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            store.pin_root("did:a", &root).await.unwrap();
            store
                .set_item_high_water(&vault, &BTreeMap::from([("i".to_owned(), mark(3, 7))]))
                .await
                .unwrap();
            // Lower marks never overwrite higher ones.
            store
                .set_item_high_water(&vault, &BTreeMap::from([("i".to_owned(), mark(2, 1))]))
                .await
                .unwrap();
            store
                .set_meta_high_water(&vault, (4, [9; 32]))
                .await
                .unwrap();
            store
                .set_meta_high_water(&vault, (3, [1; 32]))
                .await
                .unwrap();
            store
                .remember_revocations("did:a", &BTreeSet::from([DeviceId("dev".into())]))
                .await
                .unwrap();
        }
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root));
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["i"],
            mark(3, 7)
        );
        assert_eq!(
            store.meta_high_water(&vault).await.unwrap(),
            Some((4, [9; 32]))
        );
        assert!(
            store
                .revocations("did:a")
                .await
                .unwrap()
                .contains(&DeviceId("dev".into()))
        );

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

    #[tokio::test]
    async fn caches_account_records_and_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse("at:space/did:a/academy.rawkode.dern.vault/v").unwrap();
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![dern_core::ports::RepoSnapshot {
                did: "did:a".into(),
                records: vec![],
                rev: Some("3lzy".into()),
            }],
        };
        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            assert!(store.cached_account("did:a").await.unwrap().is_none());
            store
                .cache_account("did:a", &AccountRecords::default())
                .await
                .unwrap();
            store.cache_snapshot(&snapshot).await.unwrap();
        }
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert!(store.cached_account("did:a").await.unwrap().is_some());
        assert_eq!(store.cached_snapshot(&vault).await.unwrap(), Some(snapshot));
    }

    #[tokio::test]
    async fn a_store_left_under_a_lost_key_is_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let lost = SymmetricKey::generate();
        {
            let store = TursoTrustStore::open(&path, &lost).await.unwrap();
            store
                .pin_root("did:a", &MlDsaKey::generate().verifying_key())
                .await
                .unwrap();
        }
        let key = SymmetricKey::generate();
        assert!(TursoTrustStore::open(&path, &key).await.is_err());

        TursoTrustStore::discard(&path).unwrap();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(store.pinned_root("did:a").await.unwrap(), None);
        // Nothing to discard is fine too.
        TursoTrustStore::discard(&dir.path().join("absent.db")).unwrap();
    }
}
