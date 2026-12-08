//! [`TrustStore`] on an encrypted Turso database.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use dern_core::cert::AccountRecords;
use dern_core::crypto::{SymmetricKey, VerifyingKey};
use dern_core::encoding::{Bytes, hex};
use dern_core::keys::DeviceId;
use dern_core::ports::{ItemMark, TrustStore, VaultSnapshot};
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use turso::Value;
use turso::transaction::TransactionBehavior;
use zeroize::Zeroizing;

const SCHEMA_VERSION: i64 = 1;
const BUSY_TIMEOUT_MS: u64 = 5000;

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

fn ensure_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .map_err(|e| Error::port("trust store", e))?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| Error::port("trust store", e))?;
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir).map_err(|e| Error::port("trust store", e))?;
    }
    Ok(())
}

fn harden_db_files(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            match std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(Error::port("trust store", e)),
            }
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

async fn rows_with(
    conn: &turso::Connection,
    sql: &str,
    params: Vec<Value>,
) -> Result<Vec<Vec<Value>>> {
    let mut rows = conn.query(sql, params).await.map_err(db_err)?;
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

async fn exec_with(conn: &turso::Connection, sql: &str, params: Vec<Value>) -> Result<()> {
    conn.execute(sql, params).await.map(|_| ()).map_err(db_err)
}

/// A [`TrustStore`] backed by Turso, encrypted with AEGIS-256.
pub struct TursoTrustStore {
    path: PathBuf,
    conn: turso::Connection,
    // One statement or transaction at a time: the engine may sync several
    // vaults at once, and they share this connection.
    busy: futures_util::lock::Mutex<()>,
    // Keeps the database open for the connection's lifetime.
    _db: turso::Database,
}

impl TursoTrustStore {
    /// Opens (or creates) the database at `path`, encrypted under `key`.
    pub async fn open(path: &Path, key: &SymmetricKey) -> Result<Self> {
        let path_str = path
            .to_str()
            .ok_or_else(|| Error::malformed("trust store path", "must be valid UTF-8"))?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_private_dir(parent)?;
        }
        // `turso::EncryptionOpts` takes an owned `String`; `Zeroizing` ensures
        // our local hex key buffer is wiped on drop.
        let hexkey = Zeroizing::new(hex(key.expose()));
        let db = turso::Builder::new_local(path_str)
            .experimental_encryption(true)
            .with_encryption(turso::EncryptionOpts {
                cipher: "aegis256".into(),
                hexkey: (*hexkey).clone(),
            })
            .build()
            .await
            .map_err(db_err)?;
        drop(hexkey);
        let mut conn = db.connect().map_err(db_err)?;
        conn.set_transaction_behavior(TransactionBehavior::Immediate);
        conn.pragma_update("busy_timeout", BUSY_TIMEOUT_MS)
            .await
            .map_err(db_err)?;

        let version_rows = rows_with(&conn, "PRAGMA user_version", vec![]).await?;
        let user_version = match version_rows.first().and_then(|r| r.first()) {
            Some(Value::Integer(v)) => *v,
            None => 0,
            Some(other) => {
                return Err(Error::malformed(
                    "trust store",
                    format!("expected integer user_version, got {other:?}"),
                ));
            }
        };

        match user_version {
            0 => {
                conn.execute_batch(SCHEMA).await.map_err(db_err)?;
                conn.pragma_update("user_version", SCHEMA_VERSION)
                    .await
                    .map_err(db_err)?;
            }
            SCHEMA_VERSION => {}
            other if other < 0 => {
                return Err(Error::malformed(
                    "trust store",
                    format!("invalid schema version {other}"),
                ));
            }
            other => {
                return Err(Error::Protocol(format!(
                    "unsupported trust store schema version {other} (supported: {SCHEMA_VERSION})"
                )));
            }
        }
        harden_db_files(path)?;

        Ok(Self {
            path: path.to_path_buf(),
            conn,
            busy: futures_util::lock::Mutex::new(()),
            _db: db,
        })
    }

    /// Deletes the database at `path`, its write-ahead log, and any rollback
    /// journal, if they exist. Call it before a device is set up: a device
    /// without an identity has no trust worth keeping, and a database left by
    /// an abandoned set-up is encrypted under a key that was never saved, so
    /// it could never be opened again.
    pub fn discard(path: &Path) -> Result<()> {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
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
        rows_with(&self.conn, sql, params).await
    }

    async fn exec(&self, sql: &str, params: Vec<Value>) -> Result<()> {
        let _busy = self.busy.lock().await;
        exec_with(&self.conn, sql, params).await?;
        harden_db_files(&self.path)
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
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            let rows = rows_with(
                &self.conn,
                "SELECT root_key FROM pins WHERE did = ?1",
                vec![text(did)],
            )
            .await?;
            if let Some(row) = rows.first() {
                let existing = VerifyingKey::from_bytes(&Bytes(as_blob(&row[0])?))?;
                if existing != *key {
                    return Err(Error::RootKeyChanged {
                        did: did.to_owned(),
                    });
                }
                return Ok(());
            }
            exec_with(
                &self.conn,
                "INSERT INTO pins (did, root_key) VALUES (?1, ?2)",
                vec![text(did), Value::Blob(key.as_slice().to_vec())],
            )
            .await
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)?;
                Ok(())
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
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

    // The engine only ever raises marks; the store also refuses to lower
    // (version, epoch, digest) as a second line of defence.
    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()> {
        if marks.is_empty() {
            return Ok(());
        }
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            let rows = rows_with(
                &self.conn,
                "SELECT item, version, epoch, digest FROM item_marks WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
            let mut existing = BTreeMap::new();
            for r in &rows {
                existing.insert(
                    as_text(&r[0])?,
                    (as_int(&r[1])?, as_int(&r[2])?, as_digest(&r[3])?),
                );
            }
            for (item, m) in marks {
                let incoming = (m.version, m.epoch, m.digest);
                if let Some(&current) = existing.get(item.as_str())
                    && incoming <= current
                {
                    continue;
                }
                exec_with(
                    &self.conn,
                    "INSERT INTO item_marks (vault, item, version, epoch, digest) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (vault, item) DO UPDATE
                     SET version = excluded.version, epoch = excluded.epoch, digest = excluded.digest
                     WHERE excluded.version > item_marks.version
                        OR (excluded.version = item_marks.version AND excluded.epoch > item_marks.epoch)
                        OR (excluded.version = item_marks.version AND excluded.epoch = item_marks.epoch AND excluded.digest > item_marks.digest)",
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
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)?;
                Ok(())
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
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
             WHERE excluded.seq > meta_heads.seq",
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
        if devices.is_empty() {
            return Ok(());
        }
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            for d in devices {
                exec_with(
                    &self.conn,
                    "INSERT INTO revocations (did, device) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                    vec![text(did), text(&d.0)],
                )
                .await?;
            }
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)?;
                Ok(())
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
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
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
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
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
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

    #[tokio::test]
    async fn pin_root_rejects_different_key_and_allows_same_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        let root1 = MlDsaKey::generate().verifying_key();
        let root2 = MlDsaKey::generate().verifying_key();

        store.pin_root("did:a", &root1).await.unwrap();
        // Re-pinning the identical key succeeds.
        store.pin_root("did:a", &root1).await.unwrap();
        // Re-pinning a different key fails with RootKeyChanged.
        let err = store.pin_root("did:a", &root2).await.unwrap_err();
        assert!(
            matches!(err, Error::RootKeyChanged { ref did } if did == "did:a"),
            "expected RootKeyChanged, got {err:?}"
        );
        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root1));
    }

    #[tokio::test]
    async fn meta_high_water_rejects_same_seq_different_digest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        store
            .set_meta_high_water(&vault, (5, [0xAA; 32]))
            .await
            .unwrap();
        // Same seq with different digest must NOT overwrite.
        store
            .set_meta_high_water(&vault, (5, [0xFF; 32]))
            .await
            .unwrap();
        assert_eq!(
            store.meta_high_water(&vault).await.unwrap(),
            Some((5, [0xAA; 32]))
        );
        // Strictly higher seq updates.
        store
            .set_meta_high_water(&vault, (6, [0x11; 32]))
            .await
            .unwrap();
        assert_eq!(
            store.meta_high_water(&vault).await.unwrap(),
            Some((6, [0x11; 32]))
        );
    }

    #[tokio::test]
    async fn item_high_water_enforces_strict_version_epoch_digest_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        let m = |version, epoch, fill| ItemMark {
            version,
            epoch,
            digest: [fill; 32],
        };

        store
            .set_item_high_water(&vault, &BTreeMap::from([("x".into(), m(2, 5, 0x80))]))
            .await
            .unwrap();

        // Same version, lower epoch (even with higher digest) must NOT overwrite.
        store
            .set_item_high_water(&vault, &BTreeMap::from([("x".into(), m(2, 4, 0xFF))]))
            .await
            .unwrap();
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["x"],
            m(2, 5, 0x80)
        );

        // Same version, same epoch, lower digest must NOT overwrite.
        store
            .set_item_high_water(&vault, &BTreeMap::from([("x".into(), m(2, 5, 0x7F))]))
            .await
            .unwrap();
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["x"],
            m(2, 5, 0x80)
        );

        // Same version, same epoch, higher digest updates.
        store
            .set_item_high_water(&vault, &BTreeMap::from([("x".into(), m(2, 5, 0x90))]))
            .await
            .unwrap();
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["x"],
            m(2, 5, 0x90)
        );

        // Same version, higher epoch (even with lower digest) updates.
        store
            .set_item_high_water(&vault, &BTreeMap::from([("x".into(), m(2, 6, 0x01))]))
            .await
            .unwrap();
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["x"],
            m(2, 6, 0x01)
        );

        // Higher version (even with lower epoch & digest) updates.
        store
            .set_item_high_water(&vault, &BTreeMap::from([("x".into(), m(3, 1, 0x00))]))
            .await
            .unwrap();
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["x"],
            m(3, 1, 0x00)
        );
    }

    #[tokio::test]
    async fn set_item_high_water_rolls_back_atomically_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        let bad_marks = BTreeMap::from([
            ("a".to_owned(), mark(1, 1)),
            (
                "z".to_owned(),
                ItemMark {
                    version: u64::MAX,
                    epoch: 1,
                    digest: [2; 32],
                },
            ),
        ]);
        assert!(store.set_item_high_water(&vault, &bad_marks).await.is_err());
        assert!(
            store.item_high_water(&vault).await.unwrap().is_empty(),
            "failed batch must roll back completely"
        );
    }

    #[tokio::test]
    async fn pragmas_schema_version_and_discard_work() {
        let dir = tempfile::tempdir().unwrap();
        let state_dir = dir.path().join("state");
        let path = state_dir.join("dern.db");
        let key = SymmetricKey::generate();
        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            let busy_rows = rows_with(&store.conn, "PRAGMA busy_timeout", vec![])
                .await
                .unwrap();
            assert_eq!(busy_rows[0][0], Value::Integer(5000));

            let uv_rows = rows_with(&store.conn, "PRAGMA user_version", vec![])
                .await
                .unwrap();
            assert_eq!(uv_rows[0][0], Value::Integer(SCHEMA_VERSION));

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let dir_mode = std::fs::metadata(&state_dir).unwrap().permissions().mode() & 0o777;
                assert_eq!(dir_mode, 0o700);
                for suffix in ["", "-wal", "-shm"] {
                    let mut f = path.as_os_str().to_owned();
                    f.push(suffix);
                    if let Ok(meta) = std::fs::metadata(&f) {
                        assert_eq!(meta.permissions().mode() & 0o777, 0o600, "suffix {suffix}");
                    }
                }
            }

            // Simulate a future incompatible schema version.
            store
                .conn
                .pragma_update("user_version", SCHEMA_VERSION + 1)
                .await
                .unwrap();
        }
        assert!(
            TursoTrustStore::open(&path, &key).await.is_err(),
            "newer schema version must be rejected"
        );

        let mut journal = path.as_os_str().to_owned();
        journal.push("-journal");
        std::fs::write(&journal, b"stale").unwrap();
        TursoTrustStore::discard(&path).unwrap();
        assert!(!path.exists());
        assert!(!Path::new(&journal).exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn non_utf8_path_is_rejected() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt as _;
        let bad = Path::new(OsStr::from_bytes(b"/tmp/bad\xff/dern.db"));
        assert!(
            TursoTrustStore::open(bad, &SymmetricKey::generate())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn concurrent_item_mark_updates_keep_highest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let store = std::sync::Arc::new(TursoTrustStore::open(&path, &key).await.unwrap());

        let mut tasks = Vec::new();
        for v in 1u64..=20 {
            let s = std::sync::Arc::clone(&store);
            let vault = vault.clone();
            tasks.push(tokio::spawn(async move {
                s.set_item_high_water(
                    &vault,
                    &BTreeMap::from([("shared".to_owned(), mark(v, u8::try_from(v).unwrap()))]),
                )
                .await
                .unwrap();
            }));
        }
        for t in tasks {
            t.await.unwrap();
        }
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["shared"],
            mark(20, 20)
        );
    }

    #[tokio::test]
    async fn remember_revocations_persists_multiple_devices_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let devs = BTreeSet::from([
            DeviceId("d1".into()),
            DeviceId("d2".into()),
            DeviceId("d3".into()),
        ]);
        store.remember_revocations("did:a", &devs).await.unwrap();
        // Idempotent repeat does not fail or duplicate.
        store.remember_revocations("did:a", &devs).await.unwrap();
        assert_eq!(store.revocations("did:a").await.unwrap(), devs);
    }
}
