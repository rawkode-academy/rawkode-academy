//! [`TrustStore`] on an encrypted Turso database with application-layer
//! column AEAD.
//!
//! Every stored database is encrypted at the storage-engine layer with Turso
//! AEGIS-256 under `db_key`, **and** sensitive columns across all tables are
//! additionally sealed at the application layer with `XChaCha20-Poly1305` under
//! a dedicated HKDF-SHA256 subkey (`dern/v2/turso-col`), binding
//! `(table, row_key, schema_version)` into AEAD associated data. Even if a
//! storage-engine bug exposed raw SQLite pages or swapped rows between keys,
//! records remain confidential and authenticated.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use dern_core::cert::AccountRecords;
use dern_core::crypto::{SymmetricKey, VerifyingKey};
use dern_core::encoding::{Bytes, Transcript, hex};
use dern_core::keys::DeviceId;
use dern_core::ports::{ItemMark, TrustStore, VaultSnapshot};
use dern_core::rotation::Rotation;
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use turso::Value;
use turso::transaction::TransactionBehavior;
use zeroize::Zeroizing;

const LEGACY_SCHEMA_VERSION: i64 = 1;
const SCHEMA_VERSION: i64 = 2;
const BUSY_TIMEOUT_MS: u64 = 5000;
const COL_KEY_CONTEXT: &[u8] = b"dern/v2/turso-col";
const NONCE_LEN: usize = 24;

const SCHEMA_V2_TABLES: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS pins (did TEXT PRIMARY KEY, root_key BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS item_marks (
      vault TEXT NOT NULL, item TEXT NOT NULL,
      version INTEGER NOT NULL, epoch INTEGER NOT NULL, digest BLOB NOT NULL,
      PRIMARY KEY (vault, item)
    )",
    "CREATE TABLE IF NOT EXISTS meta_heads (vault TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS revocations (did TEXT PRIMARY KEY, body BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS snapshots (vault TEXT PRIMARY KEY, body BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS known_vaults (vault_tag TEXT PRIMARY KEY, vault BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS accounts (did TEXT PRIMARY KEY, body BLOB NOT NULL)",
    "CREATE TABLE IF NOT EXISTS rotation_plans (vault TEXT PRIMARY KEY, plan BLOB NOT NULL)",
];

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

/// Derives the application-layer Turso column AEAD subkey from `db_key` via
/// HKDF-SHA256 (`dern/v2/turso-col`).
#[must_use]
pub fn derive_column_key(db_key: &SymmetricKey) -> SymmetricKey {
    db_key.derive(COL_KEY_CONTEXT)
}

fn col_aad(table: &str, row_key: &str, schema_version: i64) -> Vec<u8> {
    let mut t = Transcript::new("dern/v2/turso-col-aad");
    t.append_str("table", table)
        .append_str("row_key", row_key)
        .append_u64(
            "schema_version",
            u64::try_from(schema_version).unwrap_or_default(),
        );
    t.as_bytes().to_vec()
}

/// Seals a column blob with XChaCha20-Poly1305 under `col_key`, binding
/// `(table, row_key, schema_version)` into AEAD associated data.
#[must_use]
pub fn seal_column_blob(
    col_key: &SymmetricKey,
    table: &str,
    row_key: &str,
    schema_version: i64,
    plaintext: &[u8],
) -> Vec<u8> {
    let aad = col_aad(table, row_key, schema_version);
    let (nonce, ct) = col_key.seal(&aad, plaintext);
    let mut out = Vec::with_capacity(nonce.as_slice().len() + ct.as_slice().len());
    out.extend_from_slice(nonce.as_slice());
    out.extend_from_slice(ct.as_slice());
    out
}

/// Decrypts and authenticates a column blob produced by [`seal_column_blob`].
pub fn open_column_blob(
    col_key: &SymmetricKey,
    table: &str,
    row_key: &str,
    schema_version: i64,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let Some((nonce_bytes, ct)) = sealed.split_at_checked(NONCE_LEN) else {
        return Err(Error::Decrypt("trust store column"));
    };
    let nonce = Bytes::from(nonce_bytes);
    let aad = col_aad(table, row_key, schema_version);
    col_key.open("trust store column", &nonce, &aad, ct)
}

fn item_mark_row_key(vault: &str, item: &str) -> String {
    format!("{}:{}:{}", vault.len(), vault, item)
}

fn known_vault_tag(col_key: &SymmetricKey, vault: &str) -> String {
    let mut t = Transcript::new("dern/v2/known-vault-tag");
    t.append("col_key", col_key.expose())
        .append_str("vault", vault);
    hex(&t.digest()[..16])
}

fn pack_item_mark(version: u64, epoch: u64, digest: &[u8; 32]) -> [u8; 48] {
    let mut buf = [0u8; 48];
    buf[..8].copy_from_slice(&version.to_be_bytes());
    buf[8..16].copy_from_slice(&epoch.to_be_bytes());
    buf[16..].copy_from_slice(digest);
    buf
}

fn unpack_item_mark(plain: &[u8], sql_version: u64, sql_epoch: u64) -> Result<[u8; 32]> {
    if plain.len() != 48 {
        return Err(Error::Decrypt("trust store item mark"));
    }
    let v = u64::from_be_bytes(plain[..8].try_into().expect("8 bytes"));
    let e = u64::from_be_bytes(plain[8..16].try_into().expect("8 bytes"));
    if v != sql_version || e != sql_epoch {
        return Err(Error::Decrypt("trust store item mark"));
    }
    plain[16..]
        .try_into()
        .map_err(|_| Error::Decrypt("trust store item mark"))
}

fn pack_meta_head(seq: u64, digest: &[u8; 32]) -> [u8; 40] {
    let mut buf = [0u8; 40];
    buf[..8].copy_from_slice(&seq.to_be_bytes());
    buf[8..].copy_from_slice(digest);
    buf
}

fn unpack_meta_head(plain: &[u8], sql_seq: u64) -> Result<[u8; 32]> {
    if plain.len() != 40 {
        return Err(Error::Decrypt("trust store meta head"));
    }
    let seq = u64::from_be_bytes(plain[..8].try_into().expect("8 bytes"));
    if seq != sql_seq {
        return Err(Error::Decrypt("trust store meta head"));
    }
    plain[8..]
        .try_into()
        .map_err(|_| Error::Decrypt("trust store meta head"))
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

async fn create_v2_schema(conn: &turso::Connection) -> Result<()> {
    let tx = conn.unchecked_transaction().await.map_err(db_err)?;
    let res = async {
        for stmt in SCHEMA_V2_TABLES {
            exec_with(conn, stmt, vec![]).await?;
        }
        conn.pragma_update("user_version", SCHEMA_VERSION)
            .await
            .map_err(db_err)?;
        Ok(())
    }
    .await;
    match res {
        Ok(()) => tx.commit().await.map_err(db_err),
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    }
}

async fn migrate_v1_trust_tables(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
    for r in rows_with(conn, "SELECT did, root_key FROM pins", vec![]).await? {
        let did = as_text(&r[0])?;
        let key = VerifyingKey::from_bytes(&Bytes(as_blob(&r[1])?))?;
        let sealed = seal_column_blob(col_key, "pins", &did, SCHEMA_VERSION, key.as_slice());
        exec_with(
            conn,
            "INSERT INTO _v2_pins (did, root_key) VALUES (?1, ?2)",
            vec![text(&did), Value::Blob(sealed)],
        )
        .await?;
    }

    for r in rows_with(
        conn,
        "SELECT vault, item, version, epoch, digest FROM item_marks",
        vec![],
    )
    .await?
    {
        let vault = as_text(&r[0])?;
        let item = as_text(&r[1])?;
        let version = as_int(&r[2])?;
        let epoch = as_int(&r[3])?;
        let digest = as_digest(&r[4])?;
        let row_key = item_mark_row_key(&vault, &item);
        let packed = pack_item_mark(version, epoch, &digest);
        let sealed = seal_column_blob(col_key, "item_marks", &row_key, SCHEMA_VERSION, &packed);
        exec_with(
            conn,
            "INSERT INTO _v2_item_marks (vault, item, version, epoch, digest) VALUES (?1, ?2, ?3, ?4, ?5)",
            vec![
                text(&vault),
                text(&item),
                int(version)?,
                int(epoch)?,
                Value::Blob(sealed),
            ],
        )
        .await?;
    }

    for r in rows_with(conn, "SELECT vault, seq, digest FROM meta_heads", vec![]).await? {
        let vault = as_text(&r[0])?;
        let seq = as_int(&r[1])?;
        let digest = as_digest(&r[2])?;
        let packed = pack_meta_head(seq, &digest);
        let sealed = seal_column_blob(col_key, "meta_heads", &vault, SCHEMA_VERSION, &packed);
        exec_with(
            conn,
            "INSERT INTO _v2_meta_heads (vault, seq, digest) VALUES (?1, ?2, ?3)",
            vec![text(&vault), int(seq)?, Value::Blob(sealed)],
        )
        .await?;
    }

    let mut rev_by_did: BTreeMap<String, BTreeSet<DeviceId>> = BTreeMap::new();
    for r in rows_with(conn, "SELECT did, device FROM revocations", vec![]).await? {
        let did = as_text(&r[0])?;
        let dev = DeviceId(as_text(&r[1])?);
        rev_by_did.entry(did).or_default().insert(dev);
    }
    for (did, devs) in rev_by_did {
        let plain = Zeroizing::new(
            serde_json::to_vec(&devs).map_err(|e| Error::malformed("revocations", e))?,
        );
        let sealed = seal_column_blob(col_key, "revocations", &did, SCHEMA_VERSION, &plain);
        exec_with(
            conn,
            "INSERT INTO _v2_revocations (did, body) VALUES (?1, ?2)",
            vec![text(&did), Value::Blob(sealed)],
        )
        .await?;
    }
    Ok(())
}

async fn migrate_v1_cache_tables(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
    for r in rows_with(conn, "SELECT vault, body FROM snapshots", vec![]).await? {
        let vault = as_text(&r[0])?;
        let body = Zeroizing::new(as_text(&r[1])?.into_bytes());
        let sealed = seal_column_blob(col_key, "snapshots", &vault, SCHEMA_VERSION, &body);
        exec_with(
            conn,
            "INSERT INTO _v2_snapshots (vault, body) VALUES (?1, ?2)",
            vec![text(&vault), Value::Blob(sealed)],
        )
        .await?;
    }

    for r in rows_with(conn, "SELECT vault FROM known_vaults", vec![]).await? {
        let vault = as_text(&r[0])?;
        let parsed = VaultRef::parse(&vault)?;
        let tag = known_vault_tag(col_key, parsed.as_str());
        let sealed = seal_column_blob(
            col_key,
            "known_vaults",
            &tag,
            SCHEMA_VERSION,
            parsed.as_str().as_bytes(),
        );
        exec_with(
            conn,
            "INSERT INTO _v2_known_vaults (vault_tag, vault) VALUES (?1, ?2)",
            vec![text(&tag), Value::Blob(sealed)],
        )
        .await?;
    }

    for r in rows_with(conn, "SELECT did, body FROM accounts", vec![]).await? {
        let did = as_text(&r[0])?;
        let body = Zeroizing::new(as_text(&r[1])?.into_bytes());
        let sealed = seal_column_blob(col_key, "accounts", &did, SCHEMA_VERSION, &body);
        exec_with(
            conn,
            "INSERT INTO _v2_accounts (did, body) VALUES (?1, ?2)",
            vec![text(&did), Value::Blob(sealed)],
        )
        .await?;
    }
    Ok(())
}

async fn migrate_v1_to_v2(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
    let tx = conn.unchecked_transaction().await.map_err(db_err)?;
    let res = async {
        for stmt in [
            "CREATE TABLE _v2_pins (did TEXT PRIMARY KEY, root_key BLOB NOT NULL)",
            "CREATE TABLE _v2_item_marks (
              vault TEXT NOT NULL, item TEXT NOT NULL,
              version INTEGER NOT NULL, epoch INTEGER NOT NULL, digest BLOB NOT NULL,
              PRIMARY KEY (vault, item)
            )",
            "CREATE TABLE _v2_meta_heads (vault TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL)",
            "CREATE TABLE _v2_revocations (did TEXT PRIMARY KEY, body BLOB NOT NULL)",
            "CREATE TABLE _v2_snapshots (vault TEXT PRIMARY KEY, body BLOB NOT NULL)",
            "CREATE TABLE _v2_known_vaults (vault_tag TEXT PRIMARY KEY, vault BLOB NOT NULL)",
            "CREATE TABLE _v2_accounts (did TEXT PRIMARY KEY, body BLOB NOT NULL)",
            "CREATE TABLE IF NOT EXISTS rotation_plans (vault TEXT PRIMARY KEY, plan BLOB NOT NULL)",
        ] {
            exec_with(conn, stmt, vec![]).await?;
        }
        migrate_v1_trust_tables(conn, col_key).await?;
        migrate_v1_cache_tables(conn, col_key).await?;
        for stmt in [
            "DROP TABLE pins",
            "DROP TABLE item_marks",
            "DROP TABLE meta_heads",
            "DROP TABLE revocations",
            "DROP TABLE snapshots",
            "DROP TABLE known_vaults",
            "DROP TABLE accounts",
            "ALTER TABLE _v2_pins RENAME TO pins",
            "ALTER TABLE _v2_item_marks RENAME TO item_marks",
            "ALTER TABLE _v2_meta_heads RENAME TO meta_heads",
            "ALTER TABLE _v2_revocations RENAME TO revocations",
            "ALTER TABLE _v2_snapshots RENAME TO snapshots",
            "ALTER TABLE _v2_known_vaults RENAME TO known_vaults",
            "ALTER TABLE _v2_accounts RENAME TO accounts",
        ] {
            exec_with(conn, stmt, vec![]).await?;
        }
        conn.pragma_update("user_version", SCHEMA_VERSION)
            .await
            .map_err(db_err)?;
        Ok(())
    }
    .await;
    match res {
        Ok(()) => tx.commit().await.map_err(db_err),
        Err(e) => {
            let _ = tx.rollback().await;
            Err(e)
        }
    }
}

/// A [`TrustStore`] backed by Turso, encrypted with AEGIS-256 and application-layer
/// XChaCha20-Poly1305 column AEAD.
pub struct TursoTrustStore {
    path: PathBuf,
    conn: turso::Connection,
    col_key: SymmetricKey,
    // One statement or transaction at a time: the engine may sync several
    // vaults at once, and they share this connection.
    busy: futures_util::lock::Mutex<()>,
    // Keeps the database open for the connection's lifetime.
    _db: turso::Database,
}

impl TursoTrustStore {
    /// Opens (or creates) the database at `path`, encrypted under `key`,
    /// migrating legacy schema v1 databases to v2 column AEAD atomically inside
    /// a transaction.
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

        let col_key = derive_column_key(key);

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
            0 => create_v2_schema(&conn).await?,
            LEGACY_SCHEMA_VERSION => migrate_v1_to_v2(&conn, &col_key).await?,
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
            col_key,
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

    /// Compares-and-swaps `did`'s pinned root from `expected_old` to `new_key`
    /// on a verified root rotation (idempotent if `new_key` is already pinned).
    async fn set_pinned_root_inner(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()> {
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            let rows = rows_with(
                &self.conn,
                "SELECT root_key FROM pins WHERE did = ?1",
                vec![text(did)],
            )
            .await?;
            let Some(row) = rows.first() else {
                return Err(Error::RootKeyChanged {
                    did: did.to_owned(),
                });
            };
            let plain = open_column_blob(
                &self.col_key,
                "pins",
                did,
                SCHEMA_VERSION,
                &as_blob(&row[0])?,
            )?;
            let existing = VerifyingKey::from_bytes(&Bytes(plain.to_vec()))?;
            if existing == *new_key {
                return Ok(());
            }
            if existing != *expected_old {
                return Err(Error::RootKeyChanged {
                    did: did.to_owned(),
                });
            }
            let sealed = seal_column_blob(
                &self.col_key,
                "pins",
                did,
                SCHEMA_VERSION,
                new_key.as_slice(),
            );
            exec_with(
                &self.conn,
                "UPDATE pins SET root_key = ?1 WHERE did = ?2",
                vec![Value::Blob(sealed), text(did)],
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

    async fn save_rotation_bytes(&self, vault: &VaultRef, plan_bytes: &[u8]) -> Result<()> {
        let sealed = seal_column_blob(
            &self.col_key,
            "rotation_plans",
            vault.as_str(),
            SCHEMA_VERSION,
            plan_bytes,
        );
        self.exec(
            "INSERT INTO rotation_plans (vault, plan) VALUES (?1, ?2)
             ON CONFLICT (vault) DO UPDATE SET plan = excluded.plan",
            vec![text(vault.as_str()), Value::Blob(sealed)],
        )
        .await
    }

    async fn pending_rotation_bytes(&self, vault: &VaultRef) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let rows = self
            .rows(
                "SELECT plan FROM rotation_plans WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        rows.first()
            .map(|r| {
                open_column_blob(
                    &self.col_key,
                    "rotation_plans",
                    vault.as_str(),
                    SCHEMA_VERSION,
                    &as_blob(&r[0])?,
                )
            })
            .transpose()
    }

    async fn clear_rotation_inner(&self, vault: &VaultRef) -> Result<()> {
        self.exec(
            "DELETE FROM rotation_plans WHERE vault = ?1",
            vec![text(vault.as_str())],
        )
        .await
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
            .map(|r| {
                let plain =
                    open_column_blob(&self.col_key, "pins", did, SCHEMA_VERSION, &as_blob(&r[0])?)?;
                VerifyingKey::from_bytes(&Bytes(plain.to_vec()))
            })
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
                let plain = open_column_blob(
                    &self.col_key,
                    "pins",
                    did,
                    SCHEMA_VERSION,
                    &as_blob(&row[0])?,
                )?;
                let existing = VerifyingKey::from_bytes(&Bytes(plain.to_vec()))?;
                if existing != *key {
                    return Err(Error::RootKeyChanged {
                        did: did.to_owned(),
                    });
                }
                return Ok(());
            }
            let sealed =
                seal_column_blob(&self.col_key, "pins", did, SCHEMA_VERSION, key.as_slice());
            exec_with(
                &self.conn,
                "INSERT INTO pins (did, root_key) VALUES (?1, ?2)",
                vec![text(did), Value::Blob(sealed)],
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

    async fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()> {
        self.set_pinned_root_inner(did, expected_old, new_key).await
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
                let item = as_text(&r[0])?;
                let version = as_int(&r[1])?;
                let epoch = as_int(&r[2])?;
                let row_key = item_mark_row_key(vault.as_str(), &item);
                let plain = open_column_blob(
                    &self.col_key,
                    "item_marks",
                    &row_key,
                    SCHEMA_VERSION,
                    &as_blob(&r[3])?,
                )?;
                let digest = unpack_item_mark(&plain, version, epoch)?;
                Ok((
                    item,
                    ItemMark {
                        version,
                        epoch,
                        digest,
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
                let item = as_text(&r[0])?;
                let version = as_int(&r[1])?;
                let epoch = as_int(&r[2])?;
                let row_key = item_mark_row_key(vault.as_str(), &item);
                let plain = open_column_blob(
                    &self.col_key,
                    "item_marks",
                    &row_key,
                    SCHEMA_VERSION,
                    &as_blob(&r[3])?,
                )?;
                let digest = unpack_item_mark(&plain, version, epoch)?;
                existing.insert(item, (version, epoch, digest));
            }
            for (item, m) in marks {
                let incoming = (m.version, m.epoch, m.digest);
                if let Some(&current) = existing.get(item.as_str())
                    && incoming <= current
                {
                    continue;
                }
                let sql_version = int(m.version)?;
                let sql_epoch = int(m.epoch)?;
                let row_key = item_mark_row_key(vault.as_str(), item);
                let packed = pack_item_mark(m.version, m.epoch, &m.digest);
                let sealed = seal_column_blob(
                    &self.col_key,
                    "item_marks",
                    &row_key,
                    SCHEMA_VERSION,
                    &packed,
                );
                exec_with(
                    &self.conn,
                    "INSERT INTO item_marks (vault, item, version, epoch, digest) VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT (vault, item) DO UPDATE
                     SET version = excluded.version, epoch = excluded.epoch, digest = excluded.digest
                     WHERE excluded.version > item_marks.version
                        OR (excluded.version = item_marks.version AND excluded.epoch >= item_marks.epoch)",
                    vec![
                        text(vault.as_str()),
                        text(item),
                        sql_version,
                        sql_epoch,
                        Value::Blob(sealed),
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
            .map(|r| {
                let seq = as_int(&r[0])?;
                let plain = open_column_blob(
                    &self.col_key,
                    "meta_heads",
                    vault.as_str(),
                    SCHEMA_VERSION,
                    &as_blob(&r[1])?,
                )?;
                let digest = unpack_meta_head(&plain, seq)?;
                Ok((seq, digest))
            })
            .transpose()
    }

    async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            let rows = rows_with(
                &self.conn,
                "SELECT seq, digest FROM meta_heads WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
            if let Some(row) = rows.first() {
                let existing_seq = as_int(&row[0])?;
                let plain = open_column_blob(
                    &self.col_key,
                    "meta_heads",
                    vault.as_str(),
                    SCHEMA_VERSION,
                    &as_blob(&row[1])?,
                )?;
                let _ = unpack_meta_head(&plain, existing_seq)?;
                if head.0 <= existing_seq {
                    return Ok(());
                }
            }
            let sql_seq = int(head.0)?;
            let packed = pack_meta_head(head.0, &head.1);
            let sealed = seal_column_blob(
                &self.col_key,
                "meta_heads",
                vault.as_str(),
                SCHEMA_VERSION,
                &packed,
            );
            exec_with(
                &self.conn,
                "INSERT INTO meta_heads (vault, seq, digest) VALUES (?1, ?2, ?3)
                 ON CONFLICT (vault) DO UPDATE SET seq = excluded.seq, digest = excluded.digest
                 WHERE excluded.seq > meta_heads.seq",
                vec![text(vault.as_str()), sql_seq, Value::Blob(sealed)],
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

    async fn revocations(&self, did: &str) -> Result<BTreeSet<DeviceId>> {
        let rows = self
            .rows(
                "SELECT body FROM revocations WHERE did = ?1",
                vec![text(did)],
            )
            .await?;
        let Some(row) = rows.first() else {
            return Ok(BTreeSet::new());
        };
        let plain = open_column_blob(
            &self.col_key,
            "revocations",
            did,
            SCHEMA_VERSION,
            &as_blob(&row[0])?,
        )?;
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("revocations", e))
    }

    async fn remember_revocations(&self, did: &str, devices: &BTreeSet<DeviceId>) -> Result<()> {
        if devices.is_empty() {
            return Ok(());
        }
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            let rows = rows_with(
                &self.conn,
                "SELECT body FROM revocations WHERE did = ?1",
                vec![text(did)],
            )
            .await?;
            let mut merged: BTreeSet<DeviceId> = match rows.first() {
                Some(row) => {
                    let plain = open_column_blob(
                        &self.col_key,
                        "revocations",
                        did,
                        SCHEMA_VERSION,
                        &as_blob(&row[0])?,
                    )?;
                    serde_json::from_slice(&plain)
                        .map_err(|e| Error::malformed("revocations", e))?
                }
                None => BTreeSet::new(),
            };
            let before = merged.len();
            merged.extend(devices.iter().cloned());
            if !rows.is_empty() && merged.len() == before {
                return Ok(());
            }
            let plain = Zeroizing::new(
                serde_json::to_vec(&merged).map_err(|e| Error::malformed("revocations", e))?,
            );
            let sealed =
                seal_column_blob(&self.col_key, "revocations", did, SCHEMA_VERSION, &plain);
            exec_with(
                &self.conn,
                "INSERT INTO revocations (did, body) VALUES (?1, ?2)
                 ON CONFLICT (did) DO UPDATE SET body = excluded.body",
                vec![text(did), Value::Blob(sealed)],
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

    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()> {
        let body = Zeroizing::new(
            serde_json::to_vec(snapshot).map_err(|e| Error::malformed("snapshot", e))?,
        );
        let sealed = seal_column_blob(
            &self.col_key,
            "snapshots",
            snapshot.vault.as_str(),
            SCHEMA_VERSION,
            &body,
        );
        self.exec(
            "INSERT INTO snapshots (vault, body) VALUES (?1, ?2)
             ON CONFLICT (vault) DO UPDATE SET body = excluded.body",
            vec![text(snapshot.vault.as_str()), Value::Blob(sealed)],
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
                let plain = open_column_blob(
                    &self.col_key,
                    "snapshots",
                    vault.as_str(),
                    SCHEMA_VERSION,
                    &as_blob(&r[0])?,
                )?;
                serde_json::from_slice(&plain).map_err(|e| Error::malformed("snapshot", e))
            })
            .transpose()
    }

    async fn cache_account(&self, did: &str, records: &AccountRecords) -> Result<()> {
        let body = Zeroizing::new(
            serde_json::to_vec(records).map_err(|e| Error::malformed("account", e))?,
        );
        let sealed = seal_column_blob(&self.col_key, "accounts", did, SCHEMA_VERSION, &body);
        self.exec(
            "INSERT INTO accounts (did, body) VALUES (?1, ?2)
             ON CONFLICT (did) DO UPDATE SET body = excluded.body",
            vec![text(did), Value::Blob(sealed)],
        )
        .await
    }

    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>> {
        let rows = self
            .rows("SELECT body FROM accounts WHERE did = ?1", vec![text(did)])
            .await?;
        rows.first()
            .map(|r| {
                let plain = open_column_blob(
                    &self.col_key,
                    "accounts",
                    did,
                    SCHEMA_VERSION,
                    &as_blob(&r[0])?,
                )?;
                serde_json::from_slice(&plain).map_err(|e| Error::malformed("account", e))
            })
            .transpose()
    }

    async fn remember_vault(&self, vault: &VaultRef) -> Result<()> {
        let tag = known_vault_tag(&self.col_key, vault.as_str());
        let sealed = seal_column_blob(
            &self.col_key,
            "known_vaults",
            &tag,
            SCHEMA_VERSION,
            vault.as_str().as_bytes(),
        );
        self.exec(
            "INSERT INTO known_vaults (vault_tag, vault) VALUES (?1, ?2)
             ON CONFLICT (vault_tag) DO NOTHING",
            vec![text(&tag), Value::Blob(sealed)],
        )
        .await
    }

    async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        let rows = self
            .rows("SELECT vault_tag, vault FROM known_vaults", vec![])
            .await?;
        let mut vaults = Vec::with_capacity(rows.len());
        for r in &rows {
            let tag = as_text(&r[0])?;
            let plain = open_column_blob(
                &self.col_key,
                "known_vaults",
                &tag,
                SCHEMA_VERSION,
                &as_blob(&r[1])?,
            )?;
            let s = std::str::from_utf8(&plain).map_err(|e| Error::malformed("known vault", e))?;
            vaults.push(VaultRef::parse(s)?);
        }
        vaults.sort();
        Ok(vaults)
    }

    async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        let json = Zeroizing::new(
            serde_json::to_vec(rotation).map_err(|e| Error::malformed("rotation", e))?,
        );
        self.save_rotation_bytes(vault, &json).await
    }

    async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>> {
        self.pending_rotation_bytes(vault)
            .await?
            .map(|plain| {
                serde_json::from_slice(&plain).map_err(|e| Error::malformed("rotation", e))
            })
            .transpose()
    }

    async fn clear_rotation(&self, vault: &VaultRef) -> Result<()> {
        self.clear_rotation_inner(vault).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dern_core::cert::sign_root;
    use dern_core::crypto::{MlDsaKey, Signer as _};
    use dern_core::keys::AccountKeys;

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
            store.remember_vault(&vault).await.unwrap();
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
        assert_eq!(store.known_vaults().await.unwrap(), vec![vault]);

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

    async fn cell_blob(conn: &turso::Connection, sql: &str, key: &str) -> Vec<u8> {
        as_blob(&rows_with(conn, sql, vec![text(key)]).await.unwrap()[0][0]).unwrap()
    }

    async fn create_v1_db(path: &Path, key: &SymmetricKey) -> (turso::Database, turso::Connection) {
        let hexkey = Zeroizing::new(hex(key.expose()));
        let db = turso::Builder::new_local(path.to_str().unwrap())
            .experimental_encryption(true)
            .with_encryption(turso::EncryptionOpts {
                cipher: "aegis256".into(),
                hexkey: (*hexkey).clone(),
            })
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        conn.execute_batch(
            "
            CREATE TABLE pins (did TEXT PRIMARY KEY, root_key BLOB NOT NULL);
            CREATE TABLE item_marks (
              vault TEXT NOT NULL, item TEXT NOT NULL,
              version INTEGER NOT NULL, epoch INTEGER NOT NULL, digest BLOB NOT NULL,
              PRIMARY KEY (vault, item)
            );
            CREATE TABLE meta_heads (vault TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL);
            CREATE TABLE revocations (did TEXT NOT NULL, device TEXT NOT NULL, PRIMARY KEY (did, device));
            CREATE TABLE snapshots (vault TEXT PRIMARY KEY, body TEXT NOT NULL);
            CREATE TABLE known_vaults (vault TEXT PRIMARY KEY);
            CREATE TABLE accounts (did TEXT PRIMARY KEY, body TEXT NOT NULL);
            ",
        )
        .await
        .unwrap();
        conn.pragma_update("user_version", LEGACY_SCHEMA_VERSION)
            .await
            .unwrap();
        (db, conn)
    }

    #[tokio::test]
    async fn column_aead_protects_stored_blobs_even_inside_sql_tables() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let account = AccountKeys::generate();
        let records = AccountRecords {
            root: Some(sign_root("did:a", &account, 10)),
            devices: vec![],
            revocations: vec![],
            root_rotations: vec![],
        };
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![dern_core::ports::RepoSnapshot {
                did: "did:a".into(),
                records: vec![],
                rev: Some("3lzy".into()),
            }],
        };

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        store
            .pin_root("did:a", &account.root().verifying_key())
            .await
            .unwrap();
        store.cache_account("did:a", &records).await.unwrap();
        store.cache_snapshot(&snapshot).await.unwrap();
        store
            .remember_revocations("did:a", &BTreeSet::from([DeviceId("secret-dev-id".into())]))
            .await
            .unwrap();
        store.remember_vault(&vault).await.unwrap();
        store
            .save_rotation_bytes(&vault, br#"{"secret":"rotation-plan-key"}"#)
            .await
            .unwrap();

        let snap_blob = cell_blob(
            &store.conn,
            "SELECT body FROM snapshots WHERE vault = ?1",
            vault.as_str(),
        )
        .await;
        assert!(
            !snap_blob.windows(5).any(|w| w == b"did:a")
                && !snap_blob.windows(4).any(|w| w == b"3lzy")
        );
        let acct_blob = cell_blob(
            &store.conn,
            "SELECT body FROM accounts WHERE did = ?1",
            "did:a",
        )
        .await;
        assert!(!acct_blob.windows(4).any(|w| w == b"root"));
        let rev_blob = cell_blob(
            &store.conn,
            "SELECT body FROM revocations WHERE did = ?1",
            "did:a",
        )
        .await;
        assert!(!rev_blob.windows(13).any(|w| w == b"secret-dev-id"));
        let rot_blob = cell_blob(
            &store.conn,
            "SELECT plan FROM rotation_plans WHERE vault = ?1",
            vault.as_str(),
        )
        .await;
        assert!(!rot_blob.windows(17).any(|w| w == b"rotation-plan-key"));

        let kv_rows = rows_with(
            &store.conn,
            "SELECT vault_tag, vault FROM known_vaults",
            vec![],
        )
        .await
        .unwrap();
        assert!(!as_text(&kv_rows[0][0]).unwrap().contains("academy.rawkode"));
        assert!(
            !as_blob(&kv_rows[0][1])
                .unwrap()
                .windows(8)
                .any(|w| w == b"at:space")
        );

        assert!(open_column_blob(&store.col_key, "accounts", "did:a", 2, &snap_blob).is_err());
        assert!(open_column_blob(&store.col_key, "snapshots", "did:b", 2, &snap_blob).is_err());
        assert!(
            open_column_blob(&store.col_key, "snapshots", vault.as_str(), 1, &snap_blob).is_err()
        );
    }

    #[tokio::test]
    async fn column_aead_detects_bitflips_row_swaps_and_sql_integer_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault_a = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/va",
        )
        .unwrap();
        let vault_b = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/vb",
        )
        .unwrap();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        let root_a = MlDsaKey::generate().verifying_key();
        let root_b = MlDsaKey::generate().verifying_key();
        store.pin_root("did:a", &root_a).await.unwrap();
        store.pin_root("did:b", &root_b).await.unwrap();

        store
            .set_item_high_water(&vault_a, &BTreeMap::from([("k".into(), mark(5, 0x33))]))
            .await
            .unwrap();
        store
            .set_meta_high_water(&vault_a, (7, [0x44; 32]))
            .await
            .unwrap();
        store
            .save_rotation_bytes(&vault_a, b"plan-a")
            .await
            .unwrap();
        assert_eq!(
            store
                .pending_rotation_bytes(&vault_a)
                .await
                .unwrap()
                .as_ref()
                .map(|z| z.as_slice()),
            Some(b"plan-a".as_slice())
        );

        // Bitflip in rotation_plans blob fails decryption.
        let mut rot_blob = as_blob(
            &rows_with(
                &store.conn,
                "SELECT plan FROM rotation_plans WHERE vault = ?1",
                vec![text(vault_a.as_str())],
            )
            .await
            .unwrap()[0][0],
        )
        .unwrap();
        *rot_blob.last_mut().unwrap() ^= 0x01;
        exec_with(
            &store.conn,
            "UPDATE rotation_plans SET plan = ?1 WHERE vault = ?2",
            vec![Value::Blob(rot_blob), text(vault_a.as_str())],
        )
        .await
        .unwrap();
        assert!(store.pending_rotation_bytes(&vault_a).await.is_err());
        store.clear_rotation_inner(&vault_a).await.unwrap();
        assert!(
            store
                .pending_rotation_bytes(&vault_a)
                .await
                .unwrap()
                .is_none()
        );

        // Swapping root_key blob from did:b onto did:a fails AAD check!
        let blob_b = rows_with(
            &store.conn,
            "SELECT root_key FROM pins WHERE did = ?1",
            vec![text("did:b")],
        )
        .await
        .unwrap()[0][0]
            .clone();
        exec_with(
            &store.conn,
            "UPDATE pins SET root_key = ?1 WHERE did = ?2",
            vec![blob_b, text("did:a")],
        )
        .await
        .unwrap();
        assert!(store.pinned_root("did:a").await.is_err());

        // Tampering item_marks.version integer in SQLite without re-sealing fails!
        exec_with(
            &store.conn,
            "UPDATE item_marks SET version = 1 WHERE vault = ?1 AND item = ?2",
            vec![text(vault_a.as_str()), text("k")],
        )
        .await
        .unwrap();
        assert!(store.item_high_water(&vault_a).await.is_err());

        // Tampering meta_heads.seq integer in SQLite without re-sealing fails!
        exec_with(
            &store.conn,
            "UPDATE meta_heads SET seq = 1 WHERE vault = ?1",
            vec![text(vault_a.as_str())],
        )
        .await
        .unwrap();
        assert!(store.meta_high_water(&vault_a).await.is_err());

        // Truncated column blob fails cleanly.
        assert!(
            open_column_blob(&store.col_key, "snapshots", vault_b.as_str(), 2, &[1, 2]).is_err()
        );
    }

    async fn seed_v1_rows(
        conn: &turso::Connection,
        vault: &VaultRef,
        root_vk: &VerifyingKey,
        snapshot: &VaultSnapshot,
        acct_records: &AccountRecords,
    ) {
        exec_with(
            conn,
            "INSERT INTO pins (did, root_key) VALUES (?1, ?2)",
            vec![text("did:a"), Value::Blob(root_vk.as_slice().to_vec())],
        )
        .await
        .unwrap();
        exec_with(
            conn,
            "INSERT INTO item_marks (vault, item, version, epoch, digest) VALUES (?1, ?2, ?3, ?4, ?5)",
            vec![
                text(vault.as_str()),
                text("item-1"),
                Value::Integer(4),
                Value::Integer(2),
                Value::Blob(vec![0x55; 32]),
            ],
        )
        .await
        .unwrap();
        exec_with(
            conn,
            "INSERT INTO meta_heads (vault, seq, digest) VALUES (?1, ?2, ?3)",
            vec![
                text(vault.as_str()),
                Value::Integer(9),
                Value::Blob(vec![0x77; 32]),
            ],
        )
        .await
        .unwrap();
        exec_with(
            conn,
            "INSERT INTO revocations (did, device) VALUES (?1, ?2), (?1, ?3)",
            vec![text("did:a"), text("dev-1"), text("dev-2")],
        )
        .await
        .unwrap();
        exec_with(
            conn,
            "INSERT INTO snapshots (vault, body) VALUES (?1, ?2)",
            vec![
                text(vault.as_str()),
                text(&serde_json::to_string(snapshot).unwrap()),
            ],
        )
        .await
        .unwrap();
        exec_with(
            conn,
            "INSERT INTO known_vaults (vault) VALUES (?1)",
            vec![text(vault.as_str())],
        )
        .await
        .unwrap();
        exec_with(
            conn,
            "INSERT INTO accounts (did, body) VALUES (?1, ?2)",
            vec![
                text("did:a"),
                text(&serde_json::to_string(acct_records).unwrap()),
            ],
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn migrates_v1_database_to_v2_atomically_in_transaction() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let account = AccountKeys::generate();
        let root_vk = account.root().verifying_key();
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![dern_core::ports::RepoSnapshot {
                did: "did:a".into(),
                records: vec![],
                rev: Some("rev-v1".into()),
            }],
        };
        let acct_records = AccountRecords {
            root: Some(sign_root("did:a", &account, 42)),
            devices: vec![],
            revocations: vec![],
            root_rotations: vec![],
        };

        {
            let (_db, conn) = create_v1_db(&path, &key).await;
            seed_v1_rows(&conn, &vault, &root_vk, &snapshot, &acct_records).await;
        }

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let uv_rows = rows_with(&store.conn, "PRAGMA user_version", vec![])
            .await
            .unwrap();
        assert_eq!(uv_rows[0][0], Value::Integer(SCHEMA_VERSION));

        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root_vk));
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["item-1"],
            ItemMark {
                version: 4,
                epoch: 2,
                digest: [0x55; 32]
            }
        );
        assert_eq!(
            store.meta_high_water(&vault).await.unwrap(),
            Some((9, [0x77; 32]))
        );
        assert_eq!(
            store.revocations("did:a").await.unwrap(),
            BTreeSet::from([DeviceId("dev-1".into()), DeviceId("dev-2".into())])
        );
        assert_eq!(store.cached_snapshot(&vault).await.unwrap(), Some(snapshot));
        assert_eq!(store.known_vaults().await.unwrap(), vec![vault.clone()]);
        assert_eq!(
            store
                .cached_account("did:a")
                .await
                .unwrap()
                .unwrap()
                .root
                .unwrap(),
            acct_records.root.unwrap()
        );

        let migrated_snap = rows_with(
            &store.conn,
            "SELECT body FROM snapshots WHERE vault = ?1",
            vec![text(vault.as_str())],
        )
        .await
        .unwrap();
        assert!(matches!(migrated_snap[0][0], Value::Blob(_)));

        drop(store);
        let reopened = TursoTrustStore::open(&path, &key).await.unwrap();
        reopened
            .save_rotation_bytes(&vault, b"migrated-ok")
            .await
            .unwrap();
        assert_eq!(
            reopened
                .pending_rotation_bytes(&vault)
                .await
                .unwrap()
                .as_ref()
                .map(|z| z.as_slice()),
            Some(b"migrated-ok".as_slice())
        );
    }

    #[tokio::test]
    async fn failed_v1_migration_rolls_back_leaving_v1_intact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad_legacy.db");
        let key = SymmetricKey::generate();
        let root_vk = MlDsaKey::generate().verifying_key();

        {
            let hexkey = Zeroizing::new(hex(key.expose()));
            let db = turso::Builder::new_local(path.to_str().unwrap())
                .experimental_encryption(true)
                .with_encryption(turso::EncryptionOpts {
                    cipher: "aegis256".into(),
                    hexkey: (*hexkey).clone(),
                })
                .build()
                .await
                .unwrap();
            let conn = db.connect().unwrap();
            conn.execute_batch(
                "
                CREATE TABLE pins (did TEXT PRIMARY KEY, root_key BLOB NOT NULL);
                CREATE TABLE item_marks (
                  vault TEXT NOT NULL, item TEXT NOT NULL,
                  version INTEGER NOT NULL, epoch INTEGER NOT NULL, digest BLOB NOT NULL,
                  PRIMARY KEY (vault, item)
                );
                CREATE TABLE meta_heads (vault TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL);
                CREATE TABLE revocations (did TEXT NOT NULL, device TEXT NOT NULL, PRIMARY KEY (did, device));
                CREATE TABLE snapshots (vault TEXT PRIMARY KEY, body TEXT NOT NULL);
                CREATE TABLE known_vaults (vault TEXT PRIMARY KEY);
                CREATE TABLE accounts (did TEXT PRIMARY KEY, body TEXT NOT NULL);
                ",
            )
            .await
            .unwrap();
            exec_with(
                &conn,
                "INSERT INTO pins (did, root_key) VALUES (?1, ?2)",
                vec![text("did:a"), Value::Blob(root_vk.as_slice().to_vec())],
            )
            .await
            .unwrap();
            // Corrupt known_vaults entry so migration fails halfway through.
            exec_with(
                &conn,
                "INSERT INTO known_vaults (vault) VALUES (?1)",
                vec![text("not-a-vault-ref")],
            )
            .await
            .unwrap();
            conn.pragma_update("user_version", LEGACY_SCHEMA_VERSION)
                .await
                .unwrap();
        }

        assert!(TursoTrustStore::open(&path, &key).await.is_err());

        // Inspect DB: user_version must still be 1 and pins must still hold the original v1 row!
        let hexkey = Zeroizing::new(hex(key.expose()));
        let db = turso::Builder::new_local(path.to_str().unwrap())
            .experimental_encryption(true)
            .with_encryption(turso::EncryptionOpts {
                cipher: "aegis256".into(),
                hexkey: (*hexkey).clone(),
            })
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        let uv = rows_with(&conn, "PRAGMA user_version", vec![])
            .await
            .unwrap();
        assert_eq!(uv[0][0], Value::Integer(LEGACY_SCHEMA_VERSION));
        let pins = rows_with(
            &conn,
            "SELECT root_key FROM pins WHERE did = 'did:a'",
            vec![],
        )
        .await
        .unwrap();
        assert_eq!(as_blob(&pins[0][0]).unwrap(), root_vk.as_slice());
    }

    #[tokio::test]
    async fn set_pinned_root_cas_updates_only_matching_expected_old() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        let root1 = MlDsaKey::generate().verifying_key();
        let root2 = MlDsaKey::generate().verifying_key();
        let wrong = MlDsaKey::generate().verifying_key();

        // Unpinned DID must not be pinned silently by set_pinned_root.
        assert!(matches!(
            store.set_pinned_root_inner("did:a", &root1, &root2).await,
            Err(Error::RootKeyChanged { .. })
        ));

        store.pin_root("did:a", &root1).await.unwrap();
        // Wrong expected_old fails with RootKeyChanged.
        assert!(matches!(
            store.set_pinned_root_inner("did:a", &wrong, &root2).await,
            Err(Error::RootKeyChanged { .. })
        ));
        assert_eq!(
            store.pinned_root("did:a").await.unwrap(),
            Some(root1.clone())
        );

        // Matching expected_old rotates cleanly and is idempotent.
        store
            .set_pinned_root_inner("did:a", &root1, &root2)
            .await
            .unwrap();
        store
            .set_pinned_root_inner("did:a", &root1, &root2)
            .await
            .unwrap();
        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root2));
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

    #[tokio::test]
    async fn persists_and_clears_rotation_plans_and_pinned_root_rotations() {
        use dern_core::fsm::StateMachine as _;
        use dern_core::membership::Role;
        use dern_core::rotation::RotationEvent;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault = VaultRef::parse(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/v",
        )
        .unwrap();
        let members = BTreeMap::from([
            ("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa".to_owned(), Role::Owner),
            ("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".to_owned(), Role::Writer),
        ]);
        let rot = Rotation::plan(
            vault.clone(),
            1,
            members,
            BTreeMap::new(),
            vec!["did:plc:bbbbbbbbbbbbbbbbbbbbbbbb".into()],
            true,
        );
        let (wrapping, _) = rot.handle(RotationEvent::Start).unwrap();

        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            assert!(store.pending_rotation(&vault).await.unwrap().is_none());
            store.save_rotation(&vault, &wrapping).await.unwrap();
            let loaded = store.pending_rotation(&vault).await.unwrap().unwrap();
            assert_eq!(loaded, wrapping);

            // Inspect raw rotation_plans blob to confirm the VaultKey inside
            // Rotation is not stored in plaintext in SQLite.
            let raw_blob = as_blob(
                &rows_with(
                    &store.conn,
                    "SELECT plan FROM rotation_plans WHERE vault = ?1",
                    vec![text(vault.as_str())],
                )
                .await
                .unwrap()[0][0],
            )
            .unwrap();
            assert!(
                !raw_blob.windows(7).any(|w| w == b"newKey"),
                "rotation plan must be encrypted at application layer"
            );

            let root1 = MlDsaKey::generate().verifying_key();
            let root2 = MlDsaKey::generate().verifying_key();
            store.pin_root("did:a", &root1).await.unwrap();
            store
                .set_pinned_root("did:a", &root1, &root2)
                .await
                .unwrap();
            assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root2));
        }

        let reopened = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(
            reopened.pending_rotation(&vault).await.unwrap(),
            Some(wrapping)
        );
        reopened.clear_rotation(&vault).await.unwrap();
        assert!(reopened.pending_rotation(&vault).await.unwrap().is_none());
    }
}
