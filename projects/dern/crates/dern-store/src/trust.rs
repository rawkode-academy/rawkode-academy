//! [`dern_core::ports::TrustStore`] on an encrypted Turso database with application-layer
//! column AEAD.
//!
//! Every stored database is encrypted at the storage-engine layer with Turso
//! AEGIS-256 under `db_key`, **and** sensitive columns across all tables are
//! additionally sealed at the application layer with `XChaCha20-Poly1305` under
//! a dedicated HKDF-SHA256 subkey (`dern/v2/turso-col`), binding
//! `(table, row_key, schema_version)` into AEAD associated data. Even if a
//! storage-engine bug exposed raw SQLite pages or swapped rows between keys,
//! records remain confidential and authenticated.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use async_trait::async_trait;
use dern_core::cert::AccountRecords;
use dern_core::crypto::{SymmetricKey, VerifyingKey};
use dern_core::encoding::{Bytes, Transcript, hex};
use dern_core::identity::IdentityCommit;
use dern_core::keys::DeviceId;
use dern_core::ports::{
    GENERATOR_HISTORY_TTL_SECS, GeneratorHistoryEntry, GeneratorHistoryStore, IndexedItemMeta,
    ItemIndexFilter, ItemMark, OutboxStore, PendingWrite, PinStore, RollbackStore, RotationStore,
    SyncCursor, TravelStore, VaultCacheStore, VaultSnapshot,
};
use dern_core::rotation::Rotation;
use dern_core::travel::TravelModeState;
use dern_core::vault::VaultRef;
use dern_core::{Error, Result};
use serde::Serialize;
use turso::Value;
use turso::transaction::TransactionBehavior;
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

const LEGACY_SCHEMA_VERSION: i64 = 1;
const SCHEMA_V2_VERSION: i64 = 2;
const SCHEMA_V3_VERSION: i64 = 3;
const SCHEMA_VERSION: i64 = 4;
const BUSY_TIMEOUT_MS: u64 = 5000;
const COL_KEY_CONTEXT: &[u8] = b"dern/v2/turso-col";
const NONCE_LEN: usize = 24;

const RECOVERY_TABLE_SQL: &str =
    "CREATE TABLE IF NOT EXISTS recovery_heads (root TEXT PRIMARY KEY, head BLOB NOT NULL)";

const AUDIT_HEADS_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS audit_heads (
  vault TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL
)";

const IDENTITY_HEADS_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS identity_heads (
  did TEXT PRIMARY KEY, seq INTEGER NOT NULL, digest BLOB NOT NULL
)";

const TRAVEL_STATE_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS travel_state (
  id TEXT PRIMARY KEY,
  blob BLOB NOT NULL
)";

const SCHEMA_V4_ONLY_TABLES: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS generator_history (
      seq INTEGER PRIMARY KEY AUTOINCREMENT,
      id TEXT NOT NULL UNIQUE,
      created_at INTEGER NOT NULL,
      blob BLOB NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_generator_history_created_at
      ON generator_history (created_at DESC, seq DESC)",
    TRAVEL_STATE_TABLE_SQL,
    RECOVERY_TABLE_SQL,
    AUDIT_HEADS_TABLE_SQL,
    IDENTITY_HEADS_TABLE_SQL,
];

const SCHEMA_V3_ONLY_TABLES: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS item_index (
      vault TEXT NOT NULL, item_id TEXT NOT NULL,
      updated_at INTEGER NOT NULL, blob BLOB NOT NULL,
      PRIMARY KEY (vault, item_id)
    )",
    "CREATE INDEX IF NOT EXISTS idx_item_index_vault_updated ON item_index (vault, updated_at DESC)",
    "CREATE TABLE IF NOT EXISTS write_outbox (
      seq INTEGER PRIMARY KEY AUTOINCREMENT,
      id TEXT NOT NULL UNIQUE,
      vault TEXT NOT NULL,
      item_id TEXT NOT NULL,
      created_at INTEGER NOT NULL,
      blob BLOB NOT NULL
    )",
    "CREATE INDEX IF NOT EXISTS idx_write_outbox_vault_seq ON write_outbox (vault, seq ASC)",
    "CREATE TABLE IF NOT EXISTS sync_cursors (
      vault TEXT NOT NULL, repo_did TEXT NOT NULL, blob BLOB NOT NULL,
      PRIMARY KEY (vault, repo_did)
    )",
];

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

fn reject_symlink(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(Error::port(
            "trust store",
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refusing to follow symlink at trust store path",
            ),
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::port("trust store", e)),
    }
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _};
        reject_symlink(dir)?;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .map_err(|e| Error::port("trust store", e))?;
        let flags = (rustix::fs::OFlags::DIRECTORY | rustix::fs::OFlags::NOFOLLOW)
            .bits()
            .cast_signed();
        let dir_file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags)
            .open(dir)
            .map_err(|e| Error::port("trust store", e))?;
        dir_file
            .set_permissions(std::fs::Permissions::from_mode(0o700))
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
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let nofollow = rustix::fs::OFlags::NOFOLLOW.bits().cast_signed();
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            match std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(nofollow)
                .open(&file)
            {
                Ok(opened) => opened
                    .set_permissions(std::fs::Permissions::from_mode(0o600))
                    .map_err(|e| Error::port("trust store", e))?,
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

fn composite_row_key(a: &str, b: &str) -> String {
    format!("{}:{}:{}", a.len(), a, b)
}

fn item_mark_row_key(vault: &str, item: &str) -> String {
    composite_row_key(vault, item)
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

const AUDIT_HEADS_V2_MAGIC: &[u8; 4] = b"AHV2";

fn pack_audit_heads(tips: &[(u64, [u8; 32])]) -> Vec<u8> {
    if tips.len() == 1 {
        return pack_meta_head(tips[0].0, &tips[0].1).to_vec();
    }
    let mut buf = Vec::with_capacity(8 + tips.len() * 40);
    buf.extend_from_slice(AUDIT_HEADS_V2_MAGIC);
    let count = u32::try_from(tips.len()).expect("audit head count fits u32");
    buf.extend_from_slice(&count.to_be_bytes());
    for (seq, digest) in tips {
        buf.extend_from_slice(&seq.to_be_bytes());
        buf.extend_from_slice(digest);
    }
    buf
}

fn unpack_audit_heads(plain: &[u8], sql_seq: u64) -> Result<Vec<(u64, [u8; 32])>> {
    if plain.len() == 40 {
        let digest = unpack_meta_head(plain, sql_seq)?;
        return Ok(vec![(sql_seq, digest)]);
    }
    if plain.len() < 8 || &plain[..4] != AUDIT_HEADS_V2_MAGIC {
        return Err(Error::Decrypt("trust store audit heads"));
    }
    let count = usize::try_from(u32::from_be_bytes(plain[4..8].try_into().expect("4 bytes")))
        .map_err(|_| Error::Decrypt("trust store audit heads"))?;
    if count == 0 || plain.len() != 8 + count.saturating_mul(40) {
        return Err(Error::Decrypt("trust store audit heads"));
    }
    let mut out = Vec::with_capacity(count);
    let mut max_seq = 0u64;
    let (chunks, _) = plain[8..].as_chunks::<40>();
    for chunk in chunks {
        let seq = u64::from_be_bytes(chunk[..8].try_into().expect("8 bytes"));
        let digest: [u8; 32] = chunk[8..].try_into().expect("32 bytes");
        max_seq = max_seq.max(seq);
        out.push((seq, digest));
    }
    if max_seq != sql_seq {
        return Err(Error::Decrypt("trust store audit heads"));
    }
    Ok(out)
}

fn identity_head_from_row(
    col_key: &SymmetricKey,
    did: &str,
    row: &[Value],
) -> Result<(u64, [u8; 32])> {
    let seq = as_int(&row[0])?;
    let plain = open_column_blob(
        col_key,
        "identity_heads",
        did,
        SCHEMA_VERSION,
        &as_blob(&row[1])?,
    )?;
    Ok((seq, unpack_meta_head(&plain, seq)?))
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

fn seal_json_blob<T: Serialize>(
    col_key: &SymmetricKey,
    table: &str,
    row_key: &str,
    what: &'static str,
    value: &T,
) -> Result<Vec<u8>> {
    let plain = Zeroizing::new(serde_json::to_vec(value).map_err(|e| Error::malformed(what, e))?);
    Ok(seal_column_blob(
        col_key,
        table,
        row_key,
        SCHEMA_VERSION,
        &plain,
    ))
}

fn open_item_index_row_ver(
    col_key: &SymmetricKey,
    vault: &str,
    item_id: &str,
    sql_updated_at: u64,
    schema_version: i64,
    sealed: &[u8],
) -> Result<IndexedItemMeta> {
    let row_key = composite_row_key(vault, item_id);
    let plain = open_column_blob(col_key, "item_index", &row_key, schema_version, sealed)?;
    let meta: IndexedItemMeta =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("item index", e))?;
    if meta.vault.as_str() != vault || meta.item_id != item_id || meta.updated_at != sql_updated_at
    {
        return Err(Error::Decrypt("trust store item index"));
    }
    Ok(meta)
}

fn open_item_index_row(
    col_key: &SymmetricKey,
    vault: &str,
    item_id: &str,
    sql_updated_at: u64,
    sealed: &[u8],
) -> Result<IndexedItemMeta> {
    open_item_index_row_ver(
        col_key,
        vault,
        item_id,
        sql_updated_at,
        SCHEMA_VERSION,
        sealed,
    )
}

fn open_outbox_row_ver(
    col_key: &SymmetricKey,
    sql_id: &str,
    sql_vault: &str,
    sql_item_id: &str,
    sql_created_at: u64,
    schema_version: i64,
    sealed: &[u8],
) -> Result<PendingWrite> {
    let plain = open_column_blob(col_key, "write_outbox", sql_id, schema_version, sealed)?;
    let entry: PendingWrite =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("write outbox", e))?;
    if entry.id != sql_id
        || entry.vault.as_str() != sql_vault
        || entry.item_id != sql_item_id
        || entry.created_at != sql_created_at
    {
        return Err(Error::Decrypt("trust store write outbox"));
    }
    Ok(entry)
}

fn open_outbox_row(
    col_key: &SymmetricKey,
    sql_id: &str,
    sql_vault: &str,
    sql_item_id: &str,
    sql_created_at: u64,
    sealed: &[u8],
) -> Result<PendingWrite> {
    open_outbox_row_ver(
        col_key,
        sql_id,
        sql_vault,
        sql_item_id,
        sql_created_at,
        SCHEMA_VERSION,
        sealed,
    )
}

fn open_sync_cursor_row_ver(
    col_key: &SymmetricKey,
    vault: &str,
    repo_did: &str,
    schema_version: i64,
    sealed: &[u8],
) -> Result<SyncCursor> {
    let row_key = composite_row_key(vault, repo_did);
    let plain = open_column_blob(col_key, "sync_cursors", &row_key, schema_version, sealed)?;
    let cursor: SyncCursor =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("sync cursor", e))?;
    if cursor.vault.as_str() != vault || cursor.repo_did != repo_did {
        return Err(Error::Decrypt("trust store sync cursor"));
    }
    Ok(cursor)
}

fn open_sync_cursor_row(
    col_key: &SymmetricKey,
    vault: &str,
    repo_did: &str,
    sealed: &[u8],
) -> Result<SyncCursor> {
    open_sync_cursor_row_ver(col_key, vault, repo_did, SCHEMA_VERSION, sealed)
}

fn open_generator_history_row(
    col_key: &SymmetricKey,
    sql_id: &str,
    sql_created_at: u64,
    sealed: &[u8],
) -> Result<GeneratorHistoryEntry> {
    let plain = open_column_blob(col_key, "generator_history", sql_id, SCHEMA_VERSION, sealed)?;
    let entry: GeneratorHistoryEntry =
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("generator history", e))?;
    if entry.id != sql_id || entry.created_at != sql_created_at {
        return Err(Error::Decrypt("trust store generator history"));
    }
    Ok(entry)
}

fn open_travel_state_row(col_key: &SymmetricKey, sealed: &[u8]) -> Result<TravelModeState> {
    let plain = open_column_blob(col_key, "travel_state", "device", SCHEMA_VERSION, sealed)?;
    serde_json::from_slice(&plain).map_err(|e| Error::malformed("travel state", e))
}

async fn ensure_v4_additive_tables(conn: &turso::Connection) -> Result<()> {
    exec_with(conn, RECOVERY_TABLE_SQL, vec![]).await?;
    exec_with(conn, AUDIT_HEADS_TABLE_SQL, vec![]).await?;
    exec_with(conn, IDENTITY_HEADS_TABLE_SQL, vec![]).await?;
    exec_with(conn, TRAVEL_STATE_TABLE_SQL, vec![]).await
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

/// Removes the content of deleted rows from the database files.
///
/// A plain `DELETE` only marks cells and pages free, and the write-ahead log
/// keeps every frame it wrote, so purged vault data would stay readable to
/// anyone holding the database key. Turso has no `secure_delete`, so this
/// rebuilds the database with `VACUUM`, which writes only live rows, then
/// checkpoints and truncates the log. Run it outside a transaction.
async fn scrub_free_space(conn: &turso::Connection) -> Result<()> {
    exec_with(conn, "VACUUM", vec![]).await?;
    rows_with(conn, "PRAGMA wal_checkpoint(TRUNCATE)", vec![]).await?;
    Ok(())
}

async fn create_v4_schema(conn: &turso::Connection) -> Result<()> {
    let tx = conn.unchecked_transaction().await.map_err(db_err)?;
    let res = async {
        for stmt in SCHEMA_V2_TABLES
            .iter()
            .chain(SCHEMA_V3_ONLY_TABLES.iter())
            .chain(SCHEMA_V4_ONLY_TABLES.iter())
        {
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

async fn migrate_v1_to_v4(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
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
        for stmt in SCHEMA_V3_ONLY_TABLES
            .iter()
            .chain(SCHEMA_V4_ONLY_TABLES.iter())
        {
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

async fn reseal_single_key_table(
    conn: &turso::Connection,
    col_key: &SymmetricKey,
    from_version: i64,
    table: &str,
    key_col: &str,
    blob_col: &str,
) -> Result<()> {
    let select_sql = format!("SELECT {key_col}, {blob_col} FROM {table}");
    let update_sql = format!("UPDATE {table} SET {blob_col} = ?1 WHERE {key_col} = ?2");
    for r in rows_with(conn, &select_sql, vec![]).await? {
        let key = as_text(&r[0])?;
        let plain = open_column_blob(col_key, table, &key, from_version, &as_blob(&r[1])?)?;
        if table == "pins" {
            VerifyingKey::from_bytes(&Bytes(plain.to_vec()))?;
        } else if table == "known_vaults" {
            let s = std::str::from_utf8(&plain).map_err(|e| Error::malformed("known vault", e))?;
            VaultRef::parse(s)?;
        }
        let resealed = seal_column_blob(col_key, table, &key, SCHEMA_VERSION, &plain);
        exec_with(conn, &update_sql, vec![Value::Blob(resealed), text(&key)]).await?;
    }
    Ok(())
}

async fn reseal_v2_tables_from(
    conn: &turso::Connection,
    col_key: &SymmetricKey,
    from_version: i64,
) -> Result<()> {
    for (table, key_col, blob_col) in [
        ("pins", "did", "root_key"),
        ("revocations", "did", "body"),
        ("snapshots", "vault", "body"),
        ("known_vaults", "vault_tag", "vault"),
        ("accounts", "did", "body"),
        ("rotation_plans", "vault", "plan"),
    ] {
        reseal_single_key_table(conn, col_key, from_version, table, key_col, blob_col).await?;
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
        let row_key = item_mark_row_key(&vault, &item);
        let plain = open_column_blob(
            col_key,
            "item_marks",
            &row_key,
            from_version,
            &as_blob(&r[4])?,
        )?;
        let _ = unpack_item_mark(&plain, version, epoch)?;
        let resealed = seal_column_blob(col_key, "item_marks", &row_key, SCHEMA_VERSION, &plain);
        exec_with(
            conn,
            "UPDATE item_marks SET digest = ?1 WHERE vault = ?2 AND item = ?3",
            vec![Value::Blob(resealed), text(&vault), text(&item)],
        )
        .await?;
    }

    for r in rows_with(conn, "SELECT vault, seq, digest FROM meta_heads", vec![]).await? {
        let vault = as_text(&r[0])?;
        let seq = as_int(&r[1])?;
        let plain = open_column_blob(
            col_key,
            "meta_heads",
            &vault,
            from_version,
            &as_blob(&r[2])?,
        )?;
        let _ = unpack_meta_head(&plain, seq)?;
        let resealed = seal_column_blob(col_key, "meta_heads", &vault, SCHEMA_VERSION, &plain);
        exec_with(
            conn,
            "UPDATE meta_heads SET digest = ?1 WHERE vault = ?2",
            vec![Value::Blob(resealed), text(&vault)],
        )
        .await?;
    }
    Ok(())
}

async fn reseal_v3_only_tables(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
    for r in rows_with(
        conn,
        "SELECT vault, item_id, updated_at, blob FROM item_index",
        vec![],
    )
    .await?
    {
        let vault = as_text(&r[0])?;
        let item_id = as_text(&r[1])?;
        let updated_at = as_int(&r[2])?;
        let meta = open_item_index_row_ver(
            col_key,
            &vault,
            &item_id,
            updated_at,
            SCHEMA_V3_VERSION,
            &as_blob(&r[3])?,
        )?;
        let row_key = composite_row_key(&vault, &item_id);
        let resealed = seal_json_blob(col_key, "item_index", &row_key, "item index", &meta)?;
        exec_with(
            conn,
            "UPDATE item_index SET blob = ?1 WHERE vault = ?2 AND item_id = ?3",
            vec![Value::Blob(resealed), text(&vault), text(&item_id)],
        )
        .await?;
    }

    for r in rows_with(
        conn,
        "SELECT id, vault, item_id, created_at, blob FROM write_outbox",
        vec![],
    )
    .await?
    {
        let id = as_text(&r[0])?;
        let vault = as_text(&r[1])?;
        let item_id = as_text(&r[2])?;
        let created_at = as_int(&r[3])?;
        let entry = open_outbox_row_ver(
            col_key,
            &id,
            &vault,
            &item_id,
            created_at,
            SCHEMA_V3_VERSION,
            &as_blob(&r[4])?,
        )?;
        let resealed = seal_json_blob(col_key, "write_outbox", &id, "write outbox", &entry)?;
        exec_with(
            conn,
            "UPDATE write_outbox SET blob = ?1 WHERE id = ?2",
            vec![Value::Blob(resealed), text(&id)],
        )
        .await?;
    }

    for r in rows_with(
        conn,
        "SELECT vault, repo_did, blob FROM sync_cursors",
        vec![],
    )
    .await?
    {
        let vault = as_text(&r[0])?;
        let repo_did = as_text(&r[1])?;
        let cursor = open_sync_cursor_row_ver(
            col_key,
            &vault,
            &repo_did,
            SCHEMA_V3_VERSION,
            &as_blob(&r[2])?,
        )?;
        let row_key = composite_row_key(&vault, &repo_did);
        let resealed = seal_json_blob(col_key, "sync_cursors", &row_key, "sync cursor", &cursor)?;
        exec_with(
            conn,
            "UPDATE sync_cursors SET blob = ?1 WHERE vault = ?2 AND repo_did = ?3",
            vec![Value::Blob(resealed), text(&vault), text(&repo_did)],
        )
        .await?;
    }
    Ok(())
}

async fn migrate_v2_to_v4(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
    let tx = conn.unchecked_transaction().await.map_err(db_err)?;
    let res = async {
        exec_with(
            conn,
            "CREATE TABLE IF NOT EXISTS rotation_plans (vault TEXT PRIMARY KEY, plan BLOB NOT NULL)",
            vec![],
        )
        .await?;
        reseal_v2_tables_from(conn, col_key, SCHEMA_V2_VERSION).await?;
        for stmt in SCHEMA_V3_ONLY_TABLES
            .iter()
            .chain(SCHEMA_V4_ONLY_TABLES.iter())
        {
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

async fn migrate_v3_to_v4(conn: &turso::Connection, col_key: &SymmetricKey) -> Result<()> {
    let tx = conn.unchecked_transaction().await.map_err(db_err)?;
    let res = async {
        reseal_v2_tables_from(conn, col_key, SCHEMA_V3_VERSION).await?;
        reseal_v3_only_tables(conn, col_key).await?;
        for stmt in SCHEMA_V4_ONLY_TABLES {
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

#[derive(Clone)]
struct CachedIndexEntry {
    meta: IndexedItemMeta,
    name_sort: String,
    name_search: String,
    kind_search: String,
    tags_search: Vec<String>,
    urls_search: Vec<String>,
    username_search: String,
}

impl CachedIndexEntry {
    fn from_meta(meta: IndexedItemMeta) -> Self {
        let name_sort = meta.name.to_lowercase();
        let name_search = meta.name.to_ascii_lowercase();
        let kind_search = meta.kind.as_str().to_ascii_lowercase();
        let tags_search = meta.tags.iter().map(|t| t.to_ascii_lowercase()).collect();
        let urls_search = meta.urls.iter().map(|u| u.to_ascii_lowercase()).collect();
        let username_search = meta
            .username
            .as_deref()
            .unwrap_or_default()
            .to_ascii_lowercase();
        Self {
            meta,
            name_sort,
            name_search,
            kind_search,
            tags_search,
            urls_search,
            username_search,
        }
    }
}

impl Zeroize for CachedIndexEntry {
    fn zeroize(&mut self) {
        self.meta.zeroize();
        self.name_sort.zeroize();
        self.name_search.zeroize();
        self.kind_search.zeroize();
        self.username_search.zeroize();
        for t in &mut self.tags_search {
            t.zeroize();
        }
        self.tags_search.clear();
        for u in &mut self.urls_search {
            u.zeroize();
        }
        self.urls_search.clear();
    }
}

impl Drop for CachedIndexEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for CachedIndexEntry {}

async fn load_verified_index(
    conn: &turso::Connection,
    col_key: &SymmetricKey,
) -> Result<BTreeMap<(String, String), CachedIndexEntry>> {
    let rows = rows_with(
        conn,
        "SELECT vault, item_id, updated_at, blob FROM item_index",
        vec![],
    )
    .await?;
    let mut entries = BTreeMap::new();
    for r in &rows {
        let vault = as_text(&r[0])?;
        let item_id = as_text(&r[1])?;
        let updated_at = as_int(&r[2])?;
        let blob = as_blob(&r[3])?;
        let meta = open_item_index_row(col_key, &vault, &item_id, updated_at, &blob)?;
        entries.insert((vault, item_id), CachedIndexEntry::from_meta(meta));
    }
    Ok(entries)
}

/// A [`dern_core::ports::TrustStore`] backed by Turso, encrypted with AEGIS-256 and application-layer
/// XChaCha20-Poly1305 column AEAD.
pub struct TursoTrustStore {
    path: PathBuf,
    conn: turso::Connection,
    col_key: SymmetricKey,
    // In-memory decrypted index cache verified against Turso column AEAD on
    // open/reload and maintained atomically after committed index updates.
    index_cache: RwLock<BTreeMap<(String, String), CachedIndexEntry>>,
    // One statement or transaction at a time: the engine may sync several
    // vaults at once, and they share this connection.
    busy: futures_util::lock::Mutex<()>,
    // Keeps the database open for the connection's lifetime.
    _db: turso::Database,
}

impl TursoTrustStore {
    /// Opens (or creates) the database at `path`, encrypted under `key`,
    /// migrating legacy schema v1, v2, and v3 databases to v4 column AEAD
    /// atomically inside a transaction.
    pub async fn open(path: &Path, key: &SymmetricKey) -> Result<Self> {
        let path_str = path
            .to_str()
            .ok_or_else(|| Error::malformed("trust store path", "must be valid UTF-8"))?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_private_dir(parent)?;
        }
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            reject_symlink(Path::new(&file))?;
        }
        // `turso::EncryptionOpts` takes an owned `String`; `Zeroizing` ensures
        // our local hex key buffer is wiped on drop.
        let hexkey = Zeroizing::new(hex(key.expose()));
        let db = turso::Builder::new_local(path_str)
            .experimental_encryption(true)
            // In-place `VACUUM` scrubs purged vault data; see `scrub_free_space`.
            .experimental_vacuum(true)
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
            0 => create_v4_schema(&conn).await?,
            LEGACY_SCHEMA_VERSION => migrate_v1_to_v4(&conn, &col_key).await?,
            SCHEMA_V2_VERSION => migrate_v2_to_v4(&conn, &col_key).await?,
            SCHEMA_V3_VERSION => migrate_v3_to_v4(&conn, &col_key).await?,
            SCHEMA_VERSION => ensure_v4_additive_tables(&conn).await?,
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
        let entries = load_verified_index(&conn, &col_key).await?;
        harden_db_files(path)?;

        Ok(Self {
            path: path.to_path_buf(),
            conn,
            col_key,
            index_cache: RwLock::new(entries),
            busy: futures_util::lock::Mutex::new(()),
            _db: db,
        })
    }

    /// Re-reads and AEAD-verifies all `item_index` rows from disk, refreshing
    /// the in-memory search cache.
    pub async fn reload_item_index(&self) -> Result<()> {
        let _busy = self.busy.lock().await;
        let entries = load_verified_index(&self.conn, &self.col_key).await?;
        *self.index_cache.write().expect("item index cache lock") = entries;
        Ok(())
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
        self.exec_if_travel_accessible(
            vault,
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

impl TursoTrustStore {
    async fn pinned_root_inner(&self, did: &str) -> Result<Option<VerifyingKey>> {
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

    async fn pin_root_inner(&self, did: &str, key: &VerifyingKey) -> Result<()> {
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

    async fn item_high_water_inner(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>> {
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
    async fn set_item_high_water_inner(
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

    async fn meta_high_water_inner(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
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

    async fn set_meta_high_water_inner(
        &self,
        vault: &VaultRef,
        head: (u64, [u8; 32]),
    ) -> Result<()> {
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

    async fn audit_high_waters_inner(&self, vault: &VaultRef) -> Result<Vec<(u64, [u8; 32])>> {
        let rows = self
            .rows(
                "SELECT seq, digest FROM audit_heads WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        let Some(r) = rows.first() else {
            return Ok(Vec::new());
        };
        let seq = as_int(&r[0])?;
        let plain = open_column_blob(
            &self.col_key,
            "audit_heads",
            vault.as_str(),
            SCHEMA_VERSION,
            &as_blob(&r[1])?,
        )?;
        unpack_audit_heads(&plain, seq)
    }

    async fn audit_high_water_inner(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        let tips = self.audit_high_waters_inner(vault).await?;
        Ok(tips.into_iter().max_by_key(|(seq, _)| *seq))
    }

    async fn set_audit_high_water_inner(
        &self,
        vault: &VaultRef,
        head: (u64, [u8; 32]),
    ) -> Result<()> {
        let _busy = self.busy.lock().await;
        let sql_seq = int(head.0)?;
        let sealed = seal_column_blob(
            &self.col_key,
            "audit_heads",
            vault.as_str(),
            SCHEMA_VERSION,
            &pack_meta_head(head.0, &head.1),
        );
        exec_with(
            &self.conn,
            "INSERT INTO audit_heads (vault, seq, digest) VALUES (?1, ?2, ?3)
             ON CONFLICT (vault) DO UPDATE SET seq = excluded.seq, digest = excluded.digest
             WHERE excluded.seq > audit_heads.seq",
            vec![text(vault.as_str()), sql_seq, Value::Blob(sealed)],
        )
        .await?;
        harden_db_files(&self.path)
    }

    async fn set_audit_high_waters_inner(
        &self,
        vault: &VaultRef,
        tips: &[(u64, [u8; 32])],
    ) -> Result<()> {
        if tips.is_empty() {
            return Ok(());
        }
        let max_seq = tips.iter().map(|(seq, _)| *seq).max().unwrap_or(0);
        let sql_seq = int(max_seq)?;
        let sealed = seal_column_blob(
            &self.col_key,
            "audit_heads",
            vault.as_str(),
            SCHEMA_VERSION,
            &pack_audit_heads(tips),
        );
        let _busy = self.busy.lock().await;
        exec_with(
            &self.conn,
            "INSERT INTO audit_heads (vault, seq, digest) VALUES (?1, ?2, ?3)
             ON CONFLICT (vault) DO UPDATE SET seq = excluded.seq, digest = excluded.digest",
            vec![text(vault.as_str()), sql_seq, Value::Blob(sealed)],
        )
        .await?;
        harden_db_files(&self.path)
    }

    async fn replace_audit_high_water_inner(
        &self,
        vault: &VaultRef,
        head: Option<(u64, [u8; 32])>,
    ) -> Result<()> {
        {
            let _busy = self.busy.lock().await;
            exec_with(
                &self.conn,
                "DELETE FROM audit_heads WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        }
        match head {
            Some(head) => self.set_audit_high_water_inner(vault, head).await,
            None => harden_db_files(&self.path),
        }
    }

    async fn revocations_inner(&self, did: &str) -> Result<BTreeSet<DeviceId>> {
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

    async fn remember_revocations_inner(
        &self,
        did: &str,
        devices: &BTreeSet<DeviceId>,
    ) -> Result<()> {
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

    /// Fails unless Travel Mode, as committed in the store, allows `vault`.
    /// Called inside the transaction that writes a vault's local copy: a
    /// sync that started before another process enabled Travel Mode must
    /// not write back what that process just purged.
    async fn require_travel_accessible_in_transaction(&self, vault: &VaultRef) -> Result<()> {
        let rows = rows_with(
            &self.conn,
            "SELECT blob FROM travel_state WHERE id = 'device'",
            vec![],
        )
        .await?;
        let state = match rows.first() {
            Some(row) => open_travel_state_row(&self.col_key, &as_blob(&row[0])?)?,
            None => TravelModeState::default(),
        };
        state.require_vault_accessible(vault)
    }

    /// Runs one write to `vault`'s local copy in a transaction that first
    /// checks Travel Mode still allows the vault.
    async fn exec_if_travel_accessible(
        &self,
        vault: &VaultRef,
        sql: &str,
        params: Vec<Value>,
    ) -> Result<()> {
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            self.require_travel_accessible_in_transaction(vault).await?;
            exec_with(&self.conn, sql, params).await
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn cache_snapshot_inner(&self, snapshot: &VaultSnapshot) -> Result<()> {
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
        self.exec_if_travel_accessible(
            &snapshot.vault,
            "INSERT INTO snapshots (vault, body) VALUES (?1, ?2)
             ON CONFLICT (vault) DO UPDATE SET body = excluded.body",
            vec![text(snapshot.vault.as_str()), Value::Blob(sealed)],
        )
        .await
    }

    async fn cached_snapshot_inner(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>> {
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

    #[cfg(test)]
    async fn cache_account_inner(&self, did: &str, records: &AccountRecords) -> Result<()> {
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

    async fn identity_head_inner(&self, did: &str) -> Result<Option<(u64, [u8; 32])>> {
        let rows = self
            .rows(
                "SELECT seq, digest FROM identity_heads WHERE did = ?1",
                vec![text(did)],
            )
            .await?;
        rows.first()
            .map(|r| identity_head_from_row(&self.col_key, did, r))
            .transpose()
    }

    /// Moves the pin from `old` to `new` unless it already names a third
    /// key. Runs inside the caller's transaction.
    async fn move_pin_in_tx(
        &self,
        did: &str,
        old: &VerifyingKey,
        new: &VerifyingKey,
    ) -> Result<()> {
        let rows = rows_with(
            &self.conn,
            "SELECT root_key FROM pins WHERE did = ?1",
            vec![text(did)],
        )
        .await?;
        let existing = match rows.first() {
            Some(row) => {
                let plain = open_column_blob(
                    &self.col_key,
                    "pins",
                    did,
                    SCHEMA_VERSION,
                    &as_blob(&row[0])?,
                )?;
                Some(VerifyingKey::from_bytes(&Bytes(plain.to_vec()))?)
            }
            None => None,
        };
        if existing.as_ref() != Some(old) && existing.as_ref() != Some(new) {
            return Err(Error::RootKeyChanged {
                did: did.to_owned(),
            });
        }
        let sealed = seal_column_blob(&self.col_key, "pins", did, SCHEMA_VERSION, new.as_slice());
        exec_with(
            &self.conn,
            "UPDATE pins SET root_key = ?1 WHERE did = ?2",
            vec![Value::Blob(sealed), text(did)],
        )
        .await?;
        Ok(())
    }

    /// Adds `revoked` to the remembered revocations. Runs inside the
    /// caller's transaction.
    async fn merge_revocations_in_tx(&self, did: &str, revoked: &BTreeSet<DeviceId>) -> Result<()> {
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
                serde_json::from_slice(&plain).map_err(|e| Error::malformed("revocations", e))?
            }
            None => BTreeSet::new(),
        };
        merged.extend(revoked.iter().cloned());
        let plain = Zeroizing::new(
            serde_json::to_vec(&merged).map_err(|e| Error::malformed("revocations", e))?,
        );
        let sealed = seal_column_blob(&self.col_key, "revocations", did, SCHEMA_VERSION, &plain);
        exec_with(
            &self.conn,
            "INSERT INTO revocations (did, body) VALUES (?1, ?2)
                 ON CONFLICT (did) DO UPDATE SET body = excluded.body",
            vec![text(did), Value::Blob(sealed)],
        )
        .await?;
        Ok(())
    }

    /// Applies a verified identity in one transaction: refuses a head older
    /// than, or different at the same position as, the one remembered;
    /// moves the pin by compare-and-swap; extends the remembered
    /// revocations; then stores the head and the cached records.
    async fn commit_identity_inner(&self, did: &str, commit: &IdentityCommit) -> Result<()> {
        let records = Zeroizing::new(
            serde_json::to_vec(&commit.records).map_err(|e| Error::malformed("account", e))?,
        );
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            if let Some((seq, digest)) = commit.head {
                let rows = rows_with(
                    &self.conn,
                    "SELECT seq, digest FROM identity_heads WHERE did = ?1",
                    vec![text(did)],
                )
                .await?;
                if let Some(row) = rows.first() {
                    let (old_seq, old_digest) = identity_head_from_row(&self.col_key, did, row)?;
                    if old_seq > seq || (old_seq == seq && old_digest != digest) {
                        return Err(Error::Rollback(format!("identity of {did}")));
                    }
                }
            }
            if let Some((old, new)) = &commit.pin {
                self.move_pin_in_tx(did, old, new).await?;
            }
            if let Some(revoked) = commit.revocations.as_ref().filter(|r| !r.is_empty()) {
                self.merge_revocations_in_tx(did, revoked).await?;
            }
            if let Some((seq, digest)) = commit.head {
                let sealed = seal_column_blob(
                    &self.col_key,
                    "identity_heads",
                    did,
                    SCHEMA_VERSION,
                    &pack_meta_head(seq, &digest),
                );
                exec_with(
                    &self.conn,
                    "INSERT INTO identity_heads (did, seq, digest) VALUES (?1, ?2, ?3)
                     ON CONFLICT (did) DO UPDATE SET seq = excluded.seq, digest = excluded.digest",
                    vec![text(did), int(seq)?, Value::Blob(sealed)],
                )
                .await?;
            }
            let sealed = seal_column_blob(&self.col_key, "accounts", did, SCHEMA_VERSION, &records);
            exec_with(
                &self.conn,
                "INSERT INTO accounts (did, body) VALUES (?1, ?2)
                 ON CONFLICT (did) DO UPDATE SET body = excluded.body",
                vec![text(did), Value::Blob(sealed)],
            )
            .await
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn cached_account_inner(&self, did: &str) -> Result<Option<AccountRecords>> {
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

    async fn remember_vault_inner(&self, vault: &VaultRef) -> Result<()> {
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

    async fn known_vaults_inner(&self) -> Result<Vec<VaultRef>> {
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

    async fn save_rotation_inner(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        let json = Zeroizing::new(
            serde_json::to_vec(rotation).map_err(|e| Error::malformed("rotation", e))?,
        );
        self.save_rotation_bytes(vault, &json).await
    }

    async fn pending_rotation_inner(&self, vault: &VaultRef) -> Result<Option<Rotation>> {
        self.pending_rotation_bytes(vault)
            .await?
            .map(|plain| {
                serde_json::from_slice(&plain).map_err(|e| Error::malformed("rotation", e))
            })
            .transpose()
    }

    async fn upsert_item_index_inner(
        &self,
        vault: &VaultRef,
        items: &[IndexedItemMeta],
    ) -> Result<()> {
        let keep: BTreeMap<_, _> = items
            .iter()
            .filter(|i| &i.vault == vault)
            .map(|i| (i.item_id.as_str(), i))
            .collect();
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            self.require_travel_accessible_in_transaction(vault).await?;
            self.reconcile_index(vault, &keep).await
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)?;
                let mut cache = self.index_cache.write().expect("item index cache lock");
                cache.retain(|(v, _), _| v != vault.as_str());
                for meta in keep.into_values() {
                    cache.insert(
                        (vault.as_str().to_owned(), meta.item_id.clone()),
                        CachedIndexEntry::from_meta(meta.clone()),
                    );
                }
                Ok(())
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn reconcile_index(
        &self,
        vault: &VaultRef,
        keep: &BTreeMap<&str, &IndexedItemMeta>,
    ) -> Result<()> {
        if keep.is_empty() {
            exec_with(
                &self.conn,
                "DELETE FROM item_index WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
        } else {
            let existing = rows_with(
                &self.conn,
                "SELECT item_id, updated_at, blob FROM item_index WHERE vault = ?1",
                vec![text(vault.as_str())],
            )
            .await?;
            // Compare authenticated metadata, never just timestamps.
            // A changed password need not rewrite the entire search index.
            let mut changed = keep.clone();
            let mut stale = Vec::new();
            for row in &existing {
                let id = as_text(&row[0])?;
                if let Some(meta) = keep.get(id.as_str()) {
                    if open_item_index_row(
                        &self.col_key,
                        vault.as_str(),
                        &id,
                        as_int(&row[1])?,
                        &as_blob(&row[2])?,
                    )
                    .is_ok_and(|old| old == **meta)
                    {
                        changed.remove(id.as_str());
                    }
                } else {
                    stale.push(id);
                }
            }
            if !stale.is_empty() {
                let mut del_stmt = self
                    .conn
                    .prepare("DELETE FROM item_index WHERE vault = ?1 AND item_id = ?2")
                    .await
                    .map_err(db_err)?;
                for id in stale {
                    del_stmt
                        .execute(vec![text(vault.as_str()), text(&id)])
                        .await
                        .map_err(db_err)?;
                }
            }
            let mut upsert_stmt = self
                .conn
                .prepare(
                    "INSERT INTO item_index (vault, item_id, updated_at, blob)
                         VALUES (?1, ?2, ?3, ?4)
                         ON CONFLICT (vault, item_id) DO UPDATE
                         SET updated_at = excluded.updated_at, blob = excluded.blob",
                )
                .await
                .map_err(db_err)?;
            for meta in changed.values() {
                let row_key = composite_row_key(vault.as_str(), &meta.item_id);
                let sealed =
                    seal_json_blob(&self.col_key, "item_index", &row_key, "item index", *meta)?;
                upsert_stmt
                    .execute(vec![
                        text(vault.as_str()),
                        text(&meta.item_id),
                        int(meta.updated_at)?,
                        Value::Blob(sealed),
                    ])
                    .await
                    .map_err(db_err)?;
            }
        }
        Ok(())
    }

    async fn remove_item_index_inner(&self, vault: &VaultRef, item_id: &str) -> Result<()> {
        let _busy = self.busy.lock().await;
        exec_with(
            &self.conn,
            "DELETE FROM item_index WHERE vault = ?1 AND item_id = ?2",
            vec![text(vault.as_str()), text(item_id)],
        )
        .await?;
        harden_db_files(&self.path)?;
        self.index_cache
            .write()
            .expect("item index cache lock")
            .remove(&(vault.as_str().to_owned(), item_id.to_owned()));
        Ok(())
    }

    fn query_item_index_inner(&self, filter: &ItemIndexFilter) -> Vec<IndexedItemMeta> {
        let url_needle = filter
            .url_host
            .as_deref()
            .map(|h| h.trim().to_ascii_lowercase());
        let cache = self.index_cache.read().expect("item index cache lock");
        let mut matched: Vec<&CachedIndexEntry> = cache
            .values()
            .filter(|entry| {
                let m = &entry.meta;
                filter.vault.as_ref().is_none_or(|v| &m.vault == v)
                    && filter
                        .kind
                        .as_ref()
                        .is_none_or(|k| m.kind.as_str() == k.as_str())
                    && filter
                        .tag
                        .as_ref()
                        .is_none_or(|t| m.tags.iter().any(|mt| mt.eq_ignore_ascii_case(t)))
                    && url_needle.as_deref().is_none_or(|needle| {
                        entry
                            .urls_search
                            .iter()
                            .any(|u| needle.is_empty() || u.contains(needle))
                    })
                    && filter.favorite.is_none_or(|f| m.favorite == f)
                    && (filter.include_archived || !m.archived)
                    && (filter.include_trashed || !m.trashed)
                    && filter.has_totp.is_none_or(|t| m.has_totp == t)
            })
            .collect();
        matched.sort_by(|a, b| {
            (Reverse(a.meta.favorite), &a.name_sort, &a.meta.item_id).cmp(&(
                Reverse(b.meta.favorite),
                &b.name_sort,
                &b.meta.item_id,
            ))
        });
        matched.into_iter().map(|e| e.meta.clone()).collect()
    }

    fn search_item_index_inner(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Vec<IndexedItemMeta> {
        let needle = query.trim().to_ascii_lowercase();
        let cache = self.index_cache.read().expect("item index cache lock");
        let mut matched: Vec<&CachedIndexEntry> = cache
            .values()
            .filter(|entry| {
                let m = &entry.meta;
                vault.is_none_or(|v| &m.vault == v)
                    && (include_archived || !m.archived)
                    && (include_trashed || !m.trashed)
                    && (needle.is_empty()
                        || entry.name_search.contains(&needle)
                        || entry.kind_search.contains(&needle)
                        || entry.username_search.contains(&needle)
                        || entry.tags_search.iter().any(|t| t.contains(&needle))
                        || entry.urls_search.iter().any(|u| u.contains(&needle)))
            })
            .collect();
        matched.sort_by(|a, b| {
            (Reverse(a.meta.favorite), &a.name_sort, &a.meta.item_id).cmp(&(
                Reverse(b.meta.favorite),
                &b.name_sort,
                &b.meta.item_id,
            ))
        });
        matched.into_iter().map(|e| e.meta.clone()).collect()
    }

    async fn enqueue_write_inner(&self, entry: &PendingWrite) -> Result<()> {
        let sql_created_at = int(entry.created_at)?;
        let sealed = seal_json_blob(
            &self.col_key,
            "write_outbox",
            &entry.id,
            "write outbox",
            entry,
        )?;
        self.exec_if_travel_accessible(
            &entry.vault,
            "INSERT INTO write_outbox (id, vault, item_id, created_at, blob)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE
             SET vault = excluded.vault,
                 item_id = excluded.item_id,
                 created_at = excluded.created_at,
                 blob = excluded.blob",
            vec![
                text(&entry.id),
                text(entry.vault.as_str()),
                text(&entry.item_id),
                sql_created_at,
                Value::Blob(sealed),
            ],
        )
        .await
    }

    async fn pending_writes_inner(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        let rows = match vault {
            Some(v) => {
                self.rows(
                    "SELECT id, vault, item_id, created_at, blob
                     FROM write_outbox WHERE vault = ?1 ORDER BY seq ASC",
                    vec![text(v.as_str())],
                )
                .await?
            }
            None => {
                self.rows(
                    "SELECT id, vault, item_id, created_at, blob
                     FROM write_outbox ORDER BY seq ASC",
                    vec![],
                )
                .await?
            }
        };
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let id = as_text(&r[0])?;
            let row_vault = as_text(&r[1])?;
            let item_id = as_text(&r[2])?;
            let created_at = as_int(&r[3])?;
            let blob = as_blob(&r[4])?;
            let entry =
                open_outbox_row(&self.col_key, &id, &row_vault, &item_id, created_at, &blob)?;
            if !entry.synced {
                out.push(entry);
            }
        }
        Ok(out)
    }

    async fn mark_write_synced_inner(&self, id: &str) -> Result<()> {
        // Once verified, the snapshot owns the record. Keeping old encrypted
        // passwords here would require decrypting all of them on every read.
        self.drop_pending_write_inner(id).await
    }

    async fn drop_pending_write_inner(&self, id: &str) -> Result<()> {
        self.exec("DELETE FROM write_outbox WHERE id = ?1", vec![text(id)])
            .await
    }

    async fn save_sync_cursor_inner(&self, cursor: &SyncCursor) -> Result<()> {
        let row_key = composite_row_key(cursor.vault.as_str(), &cursor.repo_did);
        let sealed = seal_json_blob(
            &self.col_key,
            "sync_cursors",
            &row_key,
            "sync cursor",
            cursor,
        )?;
        self.exec_if_travel_accessible(
            &cursor.vault,
            "INSERT INTO sync_cursors (vault, repo_did, blob)
             VALUES (?1, ?2, ?3)
             ON CONFLICT (vault, repo_did) DO UPDATE SET blob = excluded.blob",
            vec![
                text(cursor.vault.as_str()),
                text(&cursor.repo_did),
                Value::Blob(sealed),
            ],
        )
        .await
    }

    async fn sync_cursor_inner(
        &self,
        vault: &VaultRef,
        repo_did: &str,
    ) -> Result<Option<SyncCursor>> {
        let rows = self
            .rows(
                "SELECT blob FROM sync_cursors WHERE vault = ?1 AND repo_did = ?2",
                vec![text(vault.as_str()), text(repo_did)],
            )
            .await?;
        rows.first()
            .map(|r| {
                open_sync_cursor_row(&self.col_key, vault.as_str(), repo_did, &as_blob(&r[0])?)
            })
            .transpose()
    }

    async fn record_generated_inner(&self, entry: &GeneratorHistoryEntry) -> Result<()> {
        let sql_created_at = int(entry.created_at)?;
        let prune_cutoff = int(entry.created_at.saturating_sub(GENERATOR_HISTORY_TTL_SECS))?;
        let sealed = seal_json_blob(
            &self.col_key,
            "generator_history",
            &entry.id,
            "generator history",
            entry,
        )?;
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            exec_with(
                &self.conn,
                "DELETE FROM generator_history WHERE created_at < ?1 OR id = ?2",
                vec![prune_cutoff, text(&entry.id)],
            )
            .await?;
            exec_with(
                &self.conn,
                "INSERT INTO generator_history (id, created_at, blob) VALUES (?1, ?2, ?3)",
                vec![text(&entry.id), sql_created_at, Value::Blob(sealed)],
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

    async fn generated_history_inner(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>> {
        let _busy = self.busy.lock().await;
        if now > 0 {
            let cutoff = int(now.saturating_sub(GENERATOR_HISTORY_TTL_SECS))?;
            let deleted = self
                .conn
                .execute(
                    "DELETE FROM generator_history WHERE created_at < ?1",
                    vec![cutoff],
                )
                .await
                .map_err(db_err)?;
            if deleted > 0 {
                harden_db_files(&self.path)?;
            }
        }
        if limit == Some(0) {
            return Ok(Vec::new());
        }
        let rows = match limit {
            Some(max) => {
                let lim = i64::try_from(max).unwrap_or(i64::MAX);
                rows_with(
                    &self.conn,
                    "SELECT id, created_at, blob FROM generator_history
                     ORDER BY created_at DESC, seq DESC LIMIT ?1",
                    vec![Value::Integer(lim)],
                )
                .await?
            }
            None => {
                rows_with(
                    &self.conn,
                    "SELECT id, created_at, blob FROM generator_history
                     ORDER BY created_at DESC, seq DESC",
                    vec![],
                )
                .await?
            }
        };
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let id = as_text(&r[0])?;
            let created_at = as_int(&r[1])?;
            let blob = as_blob(&r[2])?;
            out.push(open_generator_history_row(
                &self.col_key,
                &id,
                created_at,
                &blob,
            )?);
        }
        Ok(out)
    }

    async fn prune_generated_history_inner(&self, cutoff_unix_secs: u64) -> Result<usize> {
        let cutoff = int(cutoff_unix_secs)?;
        let _busy = self.busy.lock().await;
        let deleted = self
            .conn
            .execute(
                "DELETE FROM generator_history WHERE created_at < ?1",
                vec![cutoff],
            )
            .await
            .map_err(db_err)?;
        harden_db_files(&self.path)?;
        Ok(usize::try_from(deleted).unwrap_or(usize::MAX))
    }

    async fn clear_generated_history_inner(&self) -> Result<()> {
        self.exec("DELETE FROM generator_history", vec![]).await
    }

    async fn travel_state_inner(&self) -> Result<TravelModeState> {
        let rows = self
            .rows("SELECT blob FROM travel_state WHERE id = 'device'", vec![])
            .await?;
        match rows.first() {
            Some(row) => open_travel_state_row(&self.col_key, &as_blob(&row[0])?),
            None => Ok(TravelModeState::default()),
        }
    }

    async fn save_travel_state_inner(&self, state: &TravelModeState) -> Result<()> {
        let sealed = seal_json_blob(
            &self.col_key,
            "travel_state",
            "device",
            "travel state",
            state,
        )?;
        self.exec(
            "INSERT INTO travel_state (id, blob)
             VALUES ('device', ?1)
             ON CONFLICT (id) DO UPDATE SET blob = excluded.blob",
            vec![Value::Blob(sealed)],
        )
        .await
    }

    async fn purge_vault_data_inner(&self, vault: &VaultRef) -> Result<()> {
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let vault_str = vault.as_str();
        let res = async {
            for sql in [
                "DELETE FROM snapshots WHERE vault = ?1",
                "DELETE FROM item_index WHERE vault = ?1",
                "DELETE FROM write_outbox WHERE vault = ?1",
                "DELETE FROM sync_cursors WHERE vault = ?1",
                "DELETE FROM rotation_plans WHERE vault = ?1",
            ] {
                exec_with(&self.conn, sql, vec![text(vault_str)]).await?;
            }
            Ok(())
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                self.index_cache
                    .write()
                    .expect("item index cache lock")
                    .retain(|(v, _), _| v != vault_str);
                scrub_free_space(&self.conn).await?;
                harden_db_files(&self.path)?;
                Ok(())
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn enable_travel_mode_and_purge_inner(
        &self,
        state: &TravelModeState,
    ) -> Result<Vec<VaultRef>> {
        let sealed = seal_json_blob(
            &self.col_key,
            "travel_state",
            "device",
            "travel state",
            state,
        )?;
        let safe_strs: BTreeSet<&str> = state
            .policy
            .safe_vaults
            .iter()
            .map(VaultRef::as_str)
            .collect();
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            exec_with(
                &self.conn,
                "INSERT INTO travel_state (id, blob)
                 VALUES ('device', ?1)
                 ON CONFLICT (id) DO UPDATE SET blob = excluded.blob",
                vec![Value::Blob(sealed)],
            )
            .await?;

            let mut excluded_raw = BTreeSet::new();
            for query in [
                "SELECT DISTINCT vault FROM snapshots",
                "SELECT DISTINCT vault FROM item_index",
                "SELECT DISTINCT vault FROM write_outbox",
                "SELECT DISTINCT vault FROM sync_cursors",
                "SELECT DISTINCT vault FROM rotation_plans",
            ] {
                for row in rows_with(&self.conn, query, vec![]).await? {
                    let vault_str = as_text(&row[0])?;
                    if !safe_strs.contains(vault_str.as_str()) {
                        excluded_raw.insert(vault_str);
                    }
                }
            }

            for vault_str in &excluded_raw {
                for sql in [
                    "DELETE FROM snapshots WHERE vault = ?1",
                    "DELETE FROM item_index WHERE vault = ?1",
                    "DELETE FROM write_outbox WHERE vault = ?1",
                    "DELETE FROM sync_cursors WHERE vault = ?1",
                    "DELETE FROM rotation_plans WHERE vault = ?1",
                ] {
                    exec_with(&self.conn, sql, vec![text(vault_str)]).await?;
                }
            }
            Ok(excluded_raw)
        }
        .await;
        match res {
            Ok(excluded_raw) => {
                tx.commit().await.map_err(db_err)?;
                self.index_cache
                    .write()
                    .expect("item index cache lock")
                    .retain(|(v, _), _| safe_strs.contains(v.as_str()));
                scrub_free_space(&self.conn).await?;
                harden_db_files(&self.path)?;
                let mut purged: Vec<VaultRef> = excluded_raw
                    .into_iter()
                    .filter_map(|s| VaultRef::parse(&s).ok())
                    .collect();
                purged.sort();
                purged.dedup();
                Ok(purged)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    /// Returns the root key pinned for `did`, if any.
    pub async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>> {
        self.pinned_root_inner(did).await
    }

    /// Pins `did`'s root key on first use.
    pub async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()> {
        self.pin_root_inner(did, key).await
    }

    /// The newest identity head of `did` this device verified, if pinned.
    pub async fn identity_head(&self, did: &str) -> Result<Option<(u64, [u8; 32])>> {
        self.identity_head_inner(did).await
    }

    /// Applies a verified identity atomically ([`PinStore::commit_identity`]).
    pub async fn commit_identity(&self, did: &str, commit: &IdentityCommit) -> Result<()> {
        self.commit_identity_inner(did, commit).await
    }

    /// Atomically updates a pinned root key from `expected_old` to `new_key`.
    pub async fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()> {
        self.set_pinned_root_inner(did, expected_old, new_key).await
    }

    /// Newest accepted version of each item of `vault`.
    pub async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>> {
        self.item_high_water_inner(vault).await
    }

    /// Records the newest accepted versions of `vault`'s items.
    pub async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()> {
        self.set_item_high_water_inner(vault, marks).await
    }

    /// Head of the membership log last accepted: position and digest.
    pub async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        self.meta_high_water_inner(vault).await
    }

    /// Records the accepted membership log head.
    pub async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        self.set_meta_high_water_inner(vault, head).await
    }

    /// Device revocations remembered for `did`.
    pub async fn revocations(&self, did: &str) -> Result<BTreeSet<DeviceId>> {
        self.revocations_inner(did).await
    }

    /// Remembers device revocations for `did`.
    pub async fn remember_revocations(
        &self,
        did: &str,
        devices: &BTreeSet<DeviceId>,
    ) -> Result<()> {
        self.remember_revocations_inner(did, devices).await
    }

    /// Stores a vault snapshot for offline use.
    pub async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()> {
        self.cache_snapshot_inner(snapshot).await
    }

    /// Loads the cached snapshot of `vault`.
    pub async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>> {
        self.cached_snapshot_inner(vault).await
    }

    /// Loads an account's cached records.
    pub async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>> {
        self.cached_account_inner(did).await
    }

    /// Remembers a vault this device has opened.
    pub async fn remember_vault(&self, vault: &VaultRef) -> Result<()> {
        self.remember_vault_inner(vault).await
    }

    /// Vaults this device has opened.
    pub async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        self.known_vaults_inner().await
    }

    /// Persists the current state of an in-progress key rotation for `vault`.
    pub async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        self.save_rotation_inner(vault, rotation).await
    }

    /// Loads an interrupted key rotation for `vault`, if any.
    pub async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>> {
        self.pending_rotation_inner(vault).await
    }

    /// Clears persisted rotation state for `vault`.
    pub async fn clear_rotation(&self, vault: &VaultRef) -> Result<()> {
        self.clear_rotation_inner(vault).await
    }

    /// Reconciles the normalized search/autofill index for `vault`.
    pub async fn upsert_item_index(
        &self,
        vault: &VaultRef,
        items: &[IndexedItemMeta],
    ) -> Result<()> {
        self.upsert_item_index_inner(vault, items).await
    }

    /// Removes a single item from `vault`'s normalized index.
    pub async fn remove_item_index(&self, vault: &VaultRef, item_id: &str) -> Result<()> {
        self.remove_item_index_inner(vault, item_id).await
    }

    /// Queries indexed items matching structured `filter` criteria.
    pub fn query_item_index(
        &self,
        filter: &ItemIndexFilter,
    ) -> impl std::future::Future<Output = Result<Vec<IndexedItemMeta>>> {
        std::future::ready(Ok(self.query_item_index_inner(filter)))
    }

    /// Performs a fast case-insensitive search across indexed items.
    pub fn search_item_index(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> impl std::future::Future<Output = Result<Vec<IndexedItemMeta>>> {
        std::future::ready(Ok(self.search_item_index_inner(
            vault,
            query,
            include_archived,
            include_trashed,
        )))
    }

    /// Enqueues or updates an offline item write in the outbox.
    pub async fn enqueue_write(&self, entry: &PendingWrite) -> Result<()> {
        self.enqueue_write_inner(entry).await
    }

    /// Lists unsynced pending writes in FIFO order.
    pub async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        self.pending_writes_inner(vault).await
    }

    /// Marks a queued offline write as synced.
    pub async fn mark_write_synced(&self, id: &str) -> Result<()> {
        self.mark_write_synced_inner(id).await
    }

    /// Permanently removes a queued write from the outbox.
    pub async fn drop_pending_write(&self, id: &str) -> Result<()> {
        self.drop_pending_write_inner(id).await
    }

    /// Saves the incremental delta sync cursor.
    pub async fn save_sync_cursor(&self, cursor: &SyncCursor) -> Result<()> {
        self.save_sync_cursor_inner(cursor).await
    }

    /// Loads the saved incremental delta sync cursor.
    pub async fn sync_cursor(
        &self,
        vault: &VaultRef,
        repo_did: &str,
    ) -> Result<Option<SyncCursor>> {
        self.sync_cursor_inner(vault, repo_did).await
    }

    /// Records a generated secret in encrypted local history.
    pub async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()> {
        self.record_generated_inner(entry).await
    }

    /// Lists encrypted generator history entries (newest first).
    pub async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>> {
        self.generated_history_inner(now, limit).await
    }

    /// Deletes generator history entries strictly older than `cutoff_unix_secs`.
    pub async fn prune_generated_history(&self, cutoff_unix_secs: u64) -> Result<usize> {
        self.prune_generated_history_inner(cutoff_unix_secs).await
    }

    /// Permanently clears all generator history entries.
    pub async fn clear_generated_history(&self) -> Result<()> {
        self.clear_generated_history_inner().await
    }

    /// Loads the per-device Travel Mode state persisted in this store.
    pub async fn travel_state(&self) -> Result<TravelModeState> {
        self.travel_state_inner().await
    }

    /// Persists the per-device Travel Mode state encrypted at rest.
    pub async fn save_travel_state(&self, state: &TravelModeState) -> Result<()> {
        self.save_travel_state_inner(state).await
    }

    /// Purges cached state for `vault` while keeping anti-rollback marks and trust pins.
    pub async fn purge_vault_data(&self, vault: &VaultRef) -> Result<()> {
        self.purge_vault_data_inner(vault).await
    }

    /// Atomically persists Travel Mode state and purges excluded vaults.
    pub async fn enable_travel_mode_and_purge(
        &self,
        state: &TravelModeState,
    ) -> Result<Vec<VaultRef>> {
        self.enable_travel_mode_and_purge_inner(state).await
    }
}

#[async_trait]
impl PinStore for TursoTrustStore {
    async fn pinned_root(&self, did: &str) -> Result<Option<VerifyingKey>> {
        self.pinned_root_inner(did).await
    }

    async fn pin_root(&self, did: &str, key: &VerifyingKey) -> Result<()> {
        self.pin_root_inner(did, key).await
    }

    async fn set_pinned_root(
        &self,
        did: &str,
        expected_old: &VerifyingKey,
        new_key: &VerifyingKey,
    ) -> Result<()> {
        self.set_pinned_root_inner(did, expected_old, new_key).await
    }

    async fn identity_head(&self, did: &str) -> Result<Option<(u64, [u8; 32])>> {
        self.identity_head_inner(did).await
    }

    async fn commit_identity(&self, did: &str, commit: &IdentityCommit) -> Result<()> {
        self.commit_identity_inner(did, commit).await
    }
}

#[async_trait]
impl RollbackStore for TursoTrustStore {
    async fn observe_recovery(&self, root: &str, prefixes: &[[u8; 32]]) -> Result<()> {
        let head = prefixes
            .last()
            .ok_or_else(|| Error::Protocol("empty recovery set".into()))?;
        let _busy = self.busy.lock().await;
        let tx = self.conn.unchecked_transaction().await.map_err(db_err)?;
        let res = async {
            let rows = rows_with(
                &self.conn,
                "SELECT head FROM recovery_heads WHERE root = ?1",
                vec![text(root)],
            )
            .await?;
            if let Some(row) = rows.first() {
                let old = open_column_blob(
                    &self.col_key,
                    "recovery_heads",
                    root,
                    SCHEMA_VERSION,
                    &as_blob(&row[0])?,
                )?;
                if !prefixes.iter().any(|p| p.as_slice() == old.as_slice()) {
                    return Err(Error::Protocol("stale or conflicting recovery set".into()));
                }
                if old.as_slice() == head {
                    return Ok(());
                }
            }
            let sealed =
                seal_column_blob(&self.col_key, "recovery_heads", root, SCHEMA_VERSION, head);
            exec_with(
                &self.conn,
                "INSERT OR REPLACE INTO recovery_heads (root,head) VALUES (?1,?2)",
                vec![text(root), Value::Blob(sealed)],
            )
            .await
        }
        .await;
        match res {
            Ok(()) => {
                tx.commit().await.map_err(db_err)?;
                harden_db_files(&self.path)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }

    async fn item_high_water(&self, vault: &VaultRef) -> Result<BTreeMap<String, ItemMark>> {
        self.item_high_water_inner(vault).await
    }

    async fn set_item_high_water(
        &self,
        vault: &VaultRef,
        marks: &BTreeMap<String, ItemMark>,
    ) -> Result<()> {
        self.set_item_high_water_inner(vault, marks).await
    }

    async fn meta_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        self.meta_high_water_inner(vault).await
    }

    async fn set_meta_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        self.set_meta_high_water_inner(vault, head).await
    }

    async fn audit_high_water(&self, vault: &VaultRef) -> Result<Option<(u64, [u8; 32])>> {
        self.audit_high_water_inner(vault).await
    }

    async fn audit_high_waters(&self, vault: &VaultRef) -> Result<Vec<(u64, [u8; 32])>> {
        self.audit_high_waters_inner(vault).await
    }

    async fn set_audit_high_water(&self, vault: &VaultRef, head: (u64, [u8; 32])) -> Result<()> {
        self.set_audit_high_water_inner(vault, head).await
    }

    async fn set_audit_high_waters(
        &self,
        vault: &VaultRef,
        tips: &[(u64, [u8; 32])],
    ) -> Result<()> {
        self.set_audit_high_waters_inner(vault, tips).await
    }

    async fn replace_audit_high_water(
        &self,
        vault: &VaultRef,
        head: Option<(u64, [u8; 32])>,
    ) -> Result<()> {
        self.replace_audit_high_water_inner(vault, head).await
    }

    async fn revocations(&self, did: &str) -> Result<BTreeSet<DeviceId>> {
        self.revocations_inner(did).await
    }

    async fn remember_revocations(&self, did: &str, devices: &BTreeSet<DeviceId>) -> Result<()> {
        self.remember_revocations_inner(did, devices).await
    }
}

#[async_trait]
impl VaultCacheStore for TursoTrustStore {
    async fn cache_snapshot(&self, snapshot: &VaultSnapshot) -> Result<()> {
        self.cache_snapshot_inner(snapshot).await
    }

    async fn cached_snapshot(&self, vault: &VaultRef) -> Result<Option<VaultSnapshot>> {
        self.cached_snapshot_inner(vault).await
    }

    async fn cached_account(&self, did: &str) -> Result<Option<AccountRecords>> {
        self.cached_account_inner(did).await
    }

    async fn remember_vault(&self, vault: &VaultRef) -> Result<()> {
        self.remember_vault_inner(vault).await
    }

    async fn known_vaults(&self) -> Result<Vec<VaultRef>> {
        self.known_vaults_inner().await
    }

    async fn upsert_item_index(&self, vault: &VaultRef, items: &[IndexedItemMeta]) -> Result<()> {
        self.upsert_item_index_inner(vault, items).await
    }

    async fn remove_item_index(&self, vault: &VaultRef, item_id: &str) -> Result<()> {
        self.remove_item_index_inner(vault, item_id).await
    }

    async fn query_item_index(&self, filter: &ItemIndexFilter) -> Result<Vec<IndexedItemMeta>> {
        Ok(self.query_item_index_inner(filter))
    }

    async fn search_item_index(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>> {
        Ok(self.search_item_index_inner(vault, query, include_archived, include_trashed))
    }

    async fn save_sync_cursor(&self, cursor: &SyncCursor) -> Result<()> {
        self.save_sync_cursor_inner(cursor).await
    }

    async fn sync_cursor(&self, vault: &VaultRef, repo_did: &str) -> Result<Option<SyncCursor>> {
        self.sync_cursor_inner(vault, repo_did).await
    }
}

#[async_trait]
impl OutboxStore for TursoTrustStore {
    async fn enqueue_write(&self, entry: &PendingWrite) -> Result<()> {
        self.enqueue_write_inner(entry).await
    }

    async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        self.pending_writes_inner(vault).await
    }

    async fn mark_write_synced(&self, id: &str) -> Result<()> {
        self.mark_write_synced_inner(id).await
    }

    async fn drop_pending_write(&self, id: &str) -> Result<()> {
        self.drop_pending_write_inner(id).await
    }
}

#[async_trait]
impl RotationStore for TursoTrustStore {
    async fn save_rotation(&self, vault: &VaultRef, rotation: &Rotation) -> Result<()> {
        self.save_rotation_inner(vault, rotation).await
    }

    async fn pending_rotation(&self, vault: &VaultRef) -> Result<Option<Rotation>> {
        self.pending_rotation_inner(vault).await
    }

    async fn clear_rotation(&self, vault: &VaultRef) -> Result<()> {
        self.clear_rotation_inner(vault).await
    }
}

#[async_trait]
impl GeneratorHistoryStore for TursoTrustStore {
    async fn record_generated(&self, entry: &GeneratorHistoryEntry) -> Result<()> {
        self.record_generated_inner(entry).await
    }

    async fn generated_history(
        &self,
        now: u64,
        limit: Option<usize>,
    ) -> Result<Vec<GeneratorHistoryEntry>> {
        self.generated_history_inner(now, limit).await
    }

    async fn prune_generated_history(&self, cutoff_unix_secs: u64) -> Result<usize> {
        self.prune_generated_history_inner(cutoff_unix_secs).await
    }

    async fn clear_generated_history(&self) -> Result<()> {
        self.clear_generated_history_inner().await
    }
}

#[async_trait]
impl TravelStore for TursoTrustStore {
    async fn travel_state(&self) -> Result<TravelModeState> {
        self.travel_state_inner().await
    }

    async fn save_travel_state(&self, state: &TravelModeState) -> Result<()> {
        self.save_travel_state_inner(state).await
    }

    async fn purge_vault_data(&self, vault: &VaultRef) -> Result<()> {
        self.purge_vault_data_inner(vault).await
    }

    async fn enable_travel_mode_and_purge(&self, state: &TravelModeState) -> Result<Vec<VaultRef>> {
        self.enable_travel_mode_and_purge_inner(state).await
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
    async fn commits_identity_heads_pins_and_revocations_atomically() {
        use dern_core::cert::VerifiedAccount;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let old = AccountKeys::generate();
        let new = AccountKeys::generate();
        let commit =
            |head: Option<(u64, [u8; 32])>,
             pin: Option<(VerifyingKey, VerifyingKey)>,
             revocations: Option<BTreeSet<DeviceId>>| IdentityCommit {
                account: VerifiedAccount {
                    did: "did:a".into(),
                    root: old.root().verifying_key(),
                    account_key: old.account().public_key(),
                    devices: BTreeMap::new(),
                    revoked: BTreeSet::new(),
                    revoked_devices: BTreeMap::new(),
                    rotation_seq: 0,
                    root_created_at: 0,
                    rotated_from_pinned: false,
                },
                records: AccountRecords::default(),
                head,
                pin,
                revocations,
            };
        let gone = BTreeSet::from([DeviceId("stolen".into())]);
        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            store
                .pin_root("did:a", &old.root().verifying_key())
                .await
                .unwrap();
            // An unpinned account's identity leaves no head behind.
            store
                .commit_identity("did:b", &commit(None, None, None))
                .await
                .unwrap();
            assert_eq!(store.identity_head("did:b").await.unwrap(), None);
            assert!(store.cached_account("did:b").await.unwrap().is_some());

            store
                .commit_identity(
                    "did:a",
                    &commit(Some((2, [2; 32])), None, Some(gone.clone())),
                )
                .await
                .unwrap();
        }
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(
            store.identity_head("did:a").await.unwrap(),
            Some((2, [2; 32]))
        );
        assert_eq!(store.revocations("did:a").await.unwrap(), gone);

        // An older head, or another head at the same position, is a rollback,
        // and a refused commit changes nothing.
        for head in [(1, [2; 32]), (2, [9; 32])] {
            let moved = Some((old.root().verifying_key(), new.root().verifying_key()));
            assert!(matches!(
                store
                    .commit_identity("did:a", &commit(Some(head), moved, None))
                    .await,
                Err(Error::Rollback(_))
            ));
        }
        assert_eq!(
            store.pinned_root("did:a").await.unwrap(),
            Some(old.root().verifying_key())
        );

        // The pin moves only from the key that is pinned.
        let stranger = AccountKeys::generate();
        assert!(matches!(
            store
                .commit_identity(
                    "did:a",
                    &commit(
                        Some((3, [3; 32])),
                        Some((stranger.root().verifying_key(), new.root().verifying_key())),
                        None,
                    ),
                )
                .await,
            Err(Error::RootKeyChanged { .. })
        ));
        assert_eq!(
            store.identity_head("did:a").await.unwrap(),
            Some((2, [2; 32]))
        );
        store
            .commit_identity(
                "did:a",
                &commit(
                    Some((3, [3; 32])),
                    Some((old.root().verifying_key(), new.root().verifying_key())),
                    None,
                ),
            )
            .await
            .unwrap();
        assert_eq!(
            store.pinned_root("did:a").await.unwrap(),
            Some(new.root().verifying_key())
        );
        assert_eq!(store.revocations("did:a").await.unwrap(), gone);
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
                .cache_account_inner("did:a", &AccountRecords::default())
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
        store.cache_account_inner("did:a", &records).await.unwrap();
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

        for (table, row_key, ver) in [
            ("accounts", "did:a", SCHEMA_VERSION),
            ("snapshots", "did:b", SCHEMA_VERSION),
            ("snapshots", vault.as_str(), SCHEMA_V2_VERSION),
            ("snapshots", vault.as_str(), 1),
        ] {
            assert!(open_column_blob(&store.col_key, table, row_key, ver, &snap_blob).is_err());
        }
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
    async fn recovery_prefix_pin_survives_reopen_and_rejects_forks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let pins = [[1; 32], [2; 32]];
        store.observe_recovery("a", &pins[..1]).await.unwrap();
        store.observe_recovery("a", &pins).await.unwrap();
        drop(store);
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert!(store.observe_recovery("a", &pins[..1]).await.is_err());
        assert!(
            store
                .observe_recovery("a", &[[1; 32], [3; 32]])
                .await
                .is_err()
        );
        store.observe_recovery("b", &pins[..1]).await.unwrap();
        store.observe_recovery("a", &pins).await.unwrap();
    }

    #[tokio::test]
    async fn audit_head_survives_reopen_and_never_moves_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dern.db");
        let key = SymmetricKey::generate();
        let vault =
            VaultRef::parse("at:space/did:plc:alice/academy.rawkode.dern.vault/team").unwrap();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(store.audit_high_water(&vault).await.unwrap(), None);
        store
            .set_audit_high_water(&vault, (2, [2; 32]))
            .await
            .unwrap();
        drop(store);
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_eq!(
            store.audit_high_water(&vault).await.unwrap(),
            Some((2, [2; 32]))
        );
        store
            .set_audit_high_water(&vault, (1, [1; 32]))
            .await
            .unwrap();
        assert_eq!(
            store.audit_high_water(&vault).await.unwrap(),
            Some((2, [2; 32]))
        );
        store
            .set_audit_high_water(&vault, (2, [3; 32]))
            .await
            .unwrap();
        assert_eq!(
            store.audit_high_water(&vault).await.unwrap(),
            Some((2, [2; 32]))
        );
        store
            .set_audit_high_waters(&vault, &[(2, [2; 32]), (2, [3; 32])])
            .await
            .unwrap();
        assert_eq!(
            store.audit_high_waters(&vault).await.unwrap(),
            vec![(2, [2; 32]), (2, [3; 32])]
        );
        store
            .replace_audit_high_water(&vault, Some((1, [1; 32])))
            .await
            .unwrap();
        assert_eq!(
            store.audit_high_water(&vault).await.unwrap(),
            Some((1, [1; 32]))
        );
        store.replace_audit_high_water(&vault, None).await.unwrap();
        assert_eq!(store.audit_high_water(&vault).await.unwrap(), None);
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
            [0; 32],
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

    #[derive(Default, Clone, Copy)]
    enum IndexState {
        #[default]
        Active,
        Archived,
        Trashed,
    }

    #[derive(Default, Clone, Copy)]
    struct IndexFlags {
        favorite: bool,
        state: IndexState,
        has_totp: bool,
    }

    fn make_indexed_meta(vault: &VaultRef, i: usize, flags: IndexFlags) -> IndexedItemMeta {
        use dern_core::item::ItemType;
        IndexedItemMeta {
            vault: vault.clone(),
            item_id: format!("item-{i:04}"),
            name: format!("Service Entry {i:04}"),
            kind: ItemType::parse(if i.is_multiple_of(3) {
                "#Login"
            } else if i % 3 == 1 {
                "#Database"
            } else {
                "#Secret"
            })
            .unwrap(),
            tags: vec![
                if i.is_multiple_of(2) {
                    "work".into()
                } else {
                    "personal".into()
                },
                format!("bucket-{}", i % 10),
            ],
            urls: vec![format!("https://app-{i:04}.example.internal/login")],
            favorite: flags.favorite,
            archived: matches!(flags.state, IndexState::Archived),
            trashed: matches!(flags.state, IndexState::Trashed),
            has_totp: flags.has_totp,
            username: Some(format!("user-{i:04}@example.internal")),
            card_ending: None,
            updated_at: 1_700_000_000 + u64::try_from(i).unwrap(),
        }
    }

    fn test_vault(suffix: &str) -> VaultRef {
        VaultRef::parse(&format!(
            "at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/academy.rawkode.dern.vault/{suffix}"
        ))
        .unwrap()
    }

    #[tokio::test]
    async fn item_index_5000_items_encrypted_and_sub_10ms_search() {
        use dern_core::ports::memory::MemoryTrust;
        use std::time::Instant;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index5k.db");
        let key = SymmetricKey::generate();
        let vault_a = test_vault("va");
        let vault_b = test_vault("vb");

        let items: Vec<IndexedItemMeta> = (0..5_000usize)
            .map(|i| {
                let state = if i == 4_900 {
                    IndexState::Archived
                } else if i == 4_901 {
                    IndexState::Trashed
                } else {
                    IndexState::Active
                };
                make_indexed_meta(
                    &vault_a,
                    i,
                    IndexFlags {
                        favorite: i == 4_242,
                        state,
                        has_totp: i.is_multiple_of(5),
                    },
                )
            })
            .collect();

        let mem = MemoryTrust::default();
        mem.upsert_item_index(&vault_a, &items).await.unwrap();

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        store.upsert_item_index(&vault_a, &items).await.unwrap();
        store
            .upsert_item_index(
                &vault_b,
                &[make_indexed_meta(
                    &vault_b,
                    9_999,
                    IndexFlags {
                        favorite: true,
                        has_totp: true,
                        ..Default::default()
                    },
                )],
            )
            .await
            .unwrap();

        let sample_blob = cell_blob(
            &store.conn,
            "SELECT blob FROM item_index WHERE vault = ?1 AND item_id = 'item-4242'",
            vault_a.as_str(),
        )
        .await;
        assert!(!sample_blob.windows(13).any(|w| w == b"Service Entry"));
        assert!(!sample_blob.windows(16).any(|w| w == b"example.internal"));
        let raw_db = std::fs::read(&path).unwrap();
        assert!(!raw_db.windows(13).any(|w| w == b"Service Entry"));
        assert!(!raw_db.windows(16).any(|w| w == b"example.internal"));

        let mem_hits = mem
            .search_item_index(Some(&vault_a), "4242", false, false)
            .await
            .unwrap();
        assert_eq!(mem_hits.len(), 1);
        assert_eq!(mem_hits[0].item_id, "item-4242");

        let t_turso = Instant::now();
        let turso_hits = store
            .search_item_index(Some(&vault_a), "app-4242.example", false, false)
            .await
            .unwrap();
        let turso_elapsed = t_turso.elapsed();
        assert_eq!(turso_hits.len(), 1);
        assert_eq!(turso_hits[0].item_id, "item-4242");
        assert!(
            turso_elapsed.as_millis() < 10,
            "TursoTrustStore 5k search took {turso_elapsed:?}"
        );

        let t_query = Instant::now();
        let query_hits = store
            .query_item_index(&ItemIndexFilter {
                vault: Some(vault_a.clone()),
                url_host: Some("app-4242.example.internal".into()),
                favorite: Some(true),
                has_totp: Some(false),
                ..Default::default()
            })
            .await
            .unwrap();
        let query_elapsed = t_query.elapsed();
        assert_eq!(query_hits.len(), 1);
        assert_eq!(query_hits[0].item_id, "item-4242");
        assert!(
            query_elapsed.as_millis() < 10,
            "TursoTrustStore 5k query took {query_elapsed:?}"
        );
    }

    #[tokio::test]
    async fn item_index_filters_and_reconciles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index_filter.db");
        let key = SymmetricKey::generate();
        let vault_a = test_vault("va");

        let items = vec![
            make_indexed_meta(&vault_a, 1, IndexFlags::default()),
            make_indexed_meta(&vault_a, 2, IndexFlags::default()),
            make_indexed_meta(
                &vault_a,
                3,
                IndexFlags {
                    state: IndexState::Archived,
                    ..Default::default()
                },
            ),
            make_indexed_meta(
                &vault_a,
                4,
                IndexFlags {
                    state: IndexState::Trashed,
                    ..Default::default()
                },
            ),
        ];

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        store.upsert_item_index(&vault_a, &items).await.unwrap();

        let sql = "SELECT blob FROM item_index WHERE vault = ?1 AND item_id = 'item-0001'";
        let before = cell_blob(&store.conn, sql, vault_a.as_str()).await;
        store.upsert_item_index(&vault_a, &items).await.unwrap();
        assert_eq!(cell_blob(&store.conn, sql, vault_a.as_str()).await, before);
        let mut edited = items.clone();
        edited[0].favorite = !edited[0].favorite;
        store.upsert_item_index(&vault_a, &edited).await.unwrap();
        assert_ne!(cell_blob(&store.conn, sql, vault_a.as_str()).await, before);
        store.upsert_item_index(&vault_a, &items).await.unwrap();

        for (needle, inc_arch, inc_trash, expected) in [
            ("0003", false, false, 0usize),
            ("0003", true, false, 1),
            ("0004", false, false, 0),
            ("0004", false, true, 1),
        ] {
            assert_eq!(
                store
                    .search_item_index(Some(&vault_a), needle, inc_arch, inc_trash)
                    .await
                    .unwrap()
                    .len(),
                expected
            );
        }

        store
            .remove_item_index(&vault_a, "item-0001")
            .await
            .unwrap();
        assert_eq!(
            store
                .search_item_index(Some(&vault_a), "item-0001", true, true)
                .await
                .unwrap()
                .len(),
            0
        );
        store
            .upsert_item_index(&vault_a, &items[1..3])
            .await
            .unwrap();
        assert_eq!(
            store
                .query_item_index(&ItemIndexFilter {
                    vault: Some(vault_a.clone()),
                    include_archived: true,
                    include_trashed: true,
                    ..Default::default()
                })
                .await
                .unwrap()
                .len(),
            2
        );
    }

    #[tokio::test]
    async fn item_index_rejects_aead_and_sql_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index_tamper.db");
        let key = SymmetricKey::generate();
        let vault_a = test_vault("va");
        let vault_b = test_vault("vb");

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        store
            .upsert_item_index(
                &vault_a,
                &[make_indexed_meta(&vault_a, 2, IndexFlags::default())],
            )
            .await
            .unwrap();
        store
            .upsert_item_index(
                &vault_b,
                &[make_indexed_meta(&vault_b, 9, IndexFlags::default())],
            )
            .await
            .unwrap();

        // SQL integer tampering on updated_at fails reload.
        exec_with(
            &store.conn,
            "UPDATE item_index SET updated_at = 123 WHERE vault = ?1 AND item_id = 'item-0002'",
            vec![text(vault_a.as_str())],
        )
        .await
        .unwrap();
        assert!(store.reload_item_index().await.is_err());

        // Row swap across vaults fails AAD on reload.
        let mut blob_b = cell_blob(
            &store.conn,
            "SELECT blob FROM item_index WHERE vault = ?1 AND item_id = 'item-0009'",
            vault_b.as_str(),
        )
        .await;
        exec_with(
            &store.conn,
            "UPDATE item_index SET updated_at = ?1, blob = ?2 WHERE vault = ?3 AND item_id = 'item-0002'",
            vec![
                int(1_700_000_002).unwrap(),
                Value::Blob(blob_b.clone()),
                text(vault_a.as_str()),
            ],
        )
        .await
        .unwrap();
        assert!(store.reload_item_index().await.is_err());

        // Bitflip on vault_b blob fails reopen.
        exec_with(
            &store.conn,
            "DELETE FROM item_index WHERE vault = ?1 AND item_id = 'item-0002'",
            vec![text(vault_a.as_str())],
        )
        .await
        .unwrap();
        *blob_b.last_mut().unwrap() ^= 0x01;
        exec_with(
            &store.conn,
            "UPDATE item_index SET blob = ?1 WHERE vault = ?2 AND item_id = 'item-0009'",
            vec![Value::Blob(blob_b), text(vault_b.as_str())],
        )
        .await
        .unwrap();
        drop(store);
        assert!(TursoTrustStore::open(&path, &key).await.is_err());
    }

    fn make_pending_write(
        id: &str,
        vault: &VaultRef,
        item_id: &str,
        op: dern_core::ports::OfflineWriteOp,
        created_at: u64,
    ) -> PendingWrite {
        PendingWrite {
            id: id.into(),
            vault: vault.clone(),
            item_id: item_id.into(),
            op,
            base_version: Some(3),
            base_digest: Some([0x22; 32]),
            created_at,
            synced: false,
            conflict: None,
        }
    }

    fn write_ids(xs: &[PendingWrite]) -> Vec<&str> {
        xs.iter().map(|w| w.id.as_str()).collect()
    }

    #[tokio::test]
    async fn write_outbox_persists_fifo_conflict_updates_sync_and_tamper_detection() {
        use dern_core::item::{ItemPlaintext, ItemType};
        use dern_core::ports::OfflineWriteOp;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("outbox.db");
        let key = SymmetricKey::generate();
        let vault_a = test_vault("va");
        let vault_b = test_vault("vb");
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        let mut pt = ItemPlaintext::new("secret-bank", ItemType::parse("#Login").unwrap());
        pt.fields
            .insert("password".into(), "super-offline-secret-pw".into());

        let w1 = make_pending_write("w-1", &vault_a, "i-1", OfflineWriteOp::Upsert(pt), 100);
        let w2 = make_pending_write("w-2", &vault_b, "i-2", OfflineWriteOp::Trash, 101);
        let w3 = make_pending_write("w-3", &vault_a, "i-3", OfflineWriteOp::Restore, 102);

        store.enqueue_write(&w1).await.unwrap();
        store.enqueue_write(&w2).await.unwrap();
        store.enqueue_write(&w3).await.unwrap();

        let outbox_blob = cell_blob(
            &store.conn,
            "SELECT blob FROM write_outbox WHERE id = ?1",
            "w-1",
        )
        .await;
        assert!(
            !outbox_blob
                .windows(23)
                .any(|w| w == b"super-offline-secret-pw")
        );

        assert_eq!(
            write_ids(&store.pending_writes(None).await.unwrap()),
            vec!["w-1", "w-2", "w-3"]
        );
        assert_eq!(
            write_ids(&store.pending_writes(Some(&vault_a)).await.unwrap()),
            vec!["w-1", "w-3"]
        );

        let mut w1_conflict = w1.clone();
        w1_conflict.conflict = Some("swapRecord mismatch".into());
        store.enqueue_write(&w1_conflict).await.unwrap();
        let after_conflict = store.pending_writes(None).await.unwrap();
        assert_eq!(write_ids(&after_conflict), vec!["w-1", "w-2", "w-3"]);
        assert_eq!(
            after_conflict[0].conflict.as_deref(),
            Some("swapRecord mismatch")
        );

        let w2_blob = cell_blob(
            &store.conn,
            "SELECT blob FROM write_outbox WHERE id = ?1",
            "w-2",
        )
        .await;
        store.mark_write_synced("w-2").await.unwrap();
        assert_eq!(
            write_ids(&store.pending_writes(None).await.unwrap()),
            vec!["w-1", "w-3"]
        );
        store.drop_pending_write("w-3").await.unwrap();
        assert_eq!(store.pending_writes(None).await.unwrap().len(), 1);

        // Tampering SQL created_at or swapping rows fails AEAD / consistency check.
        exec_with(
            &store.conn,
            "UPDATE write_outbox SET created_at = 999 WHERE id = ?1",
            vec![text("w-1")],
        )
        .await
        .unwrap();
        assert!(store.pending_writes(None).await.is_err());

        exec_with(
            &store.conn,
            "UPDATE write_outbox SET created_at = 100, blob = ?1 WHERE id = ?2",
            vec![Value::Blob(w2_blob), text("w-1")],
        )
        .await
        .unwrap();
        assert!(store.pending_writes(None).await.is_err());
    }

    #[tokio::test]
    async fn sync_cursors_round_trip_and_reject_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cursors.db");
        let key = SymmetricKey::generate();
        let vault_a = test_vault("va");
        let store = TursoTrustStore::open(&path, &key).await.unwrap();

        assert!(
            store
                .sync_cursor(&vault_a, "did:a")
                .await
                .unwrap()
                .is_none()
        );
        let c1 = SyncCursor {
            vault: vault_a.clone(),
            repo_did: "did:a".into(),
            rev: Some("rev-10".into()),
            last_rkeys: BTreeMap::from([("academy.rawkode.dern.item".into(), "3lzy9".into())]),
            updated_at: 500,
        };
        let c2 = SyncCursor {
            vault: vault_a.clone(),
            repo_did: "did:b".into(),
            rev: Some("rev-20".into()),
            last_rkeys: BTreeMap::new(),
            updated_at: 501,
        };
        store.save_sync_cursor(&c1).await.unwrap();
        store.save_sync_cursor(&c2).await.unwrap();
        assert_eq!(
            store.sync_cursor(&vault_a, "did:a").await.unwrap(),
            Some(c1)
        );
        assert_eq!(
            store.sync_cursor(&vault_a, "did:b").await.unwrap(),
            Some(c2)
        );

        let blob_b = rows_with(
            &store.conn,
            "SELECT blob FROM sync_cursors WHERE vault = ?1 AND repo_did = ?2",
            vec![text(vault_a.as_str()), text("did:b")],
        )
        .await
        .unwrap()[0][0]
            .clone();
        exec_with(
            &store.conn,
            "UPDATE sync_cursors SET blob = ?1 WHERE vault = ?2 AND repo_did = ?3",
            vec![blob_b, text(vault_a.as_str()), text("did:a")],
        )
        .await
        .unwrap();
        assert!(store.sync_cursor(&vault_a, "did:a").await.is_err());
    }

    async fn seed_v2_trust_rows(
        conn: &turso::Connection,
        col_key: &SymmetricKey,
        vault: &VaultRef,
        root_vk: &VerifyingKey,
    ) {
        let pin = seal_column_blob(
            col_key,
            "pins",
            "did:a",
            SCHEMA_V2_VERSION,
            root_vk.as_slice(),
        );
        exec_with(
            conn,
            "INSERT INTO pins (did, root_key) VALUES (?1, ?2)",
            vec![text("did:a"), Value::Blob(pin)],
        )
        .await
        .unwrap();

        let mark_rk = item_mark_row_key(vault.as_str(), "item-v2");
        let mark_blob = seal_column_blob(
            col_key,
            "item_marks",
            &mark_rk,
            SCHEMA_V2_VERSION,
            &pack_item_mark(7, 3, &[0x42; 32]),
        );
        exec_with(
            conn,
            "INSERT INTO item_marks (vault, item, version, epoch, digest) VALUES (?1, ?2, 7, 3, ?3)",
            vec![
                text(vault.as_str()),
                text("item-v2"),
                Value::Blob(mark_blob),
            ],
        )
        .await
        .unwrap();

        let meta_blob = seal_column_blob(
            col_key,
            "meta_heads",
            vault.as_str(),
            SCHEMA_V2_VERSION,
            &pack_meta_head(12, &[0x66; 32]),
        );
        exec_with(
            conn,
            "INSERT INTO meta_heads (vault, seq, digest) VALUES (?1, 12, ?2)",
            vec![text(vault.as_str()), Value::Blob(meta_blob)],
        )
        .await
        .unwrap();

        let revs = serde_json::to_vec(&BTreeSet::from([DeviceId("dev-v2".into())])).unwrap();
        let rev_blob = seal_column_blob(col_key, "revocations", "did:a", SCHEMA_V2_VERSION, &revs);
        exec_with(
            conn,
            "INSERT INTO revocations (did, body) VALUES (?1, ?2)",
            vec![text("did:a"), Value::Blob(rev_blob)],
        )
        .await
        .unwrap();
    }

    async fn seed_v2_cache_rows(
        conn: &turso::Connection,
        col_key: &SymmetricKey,
        vault: &VaultRef,
        snapshot: &VaultSnapshot,
        acct_records: &AccountRecords,
    ) {
        let snap_blob = seal_column_blob(
            col_key,
            "snapshots",
            vault.as_str(),
            SCHEMA_V2_VERSION,
            &serde_json::to_vec(snapshot).unwrap(),
        );
        exec_with(
            conn,
            "INSERT INTO snapshots (vault, body) VALUES (?1, ?2)",
            vec![text(vault.as_str()), Value::Blob(snap_blob)],
        )
        .await
        .unwrap();

        let tag = known_vault_tag(col_key, vault.as_str());
        let kv_blob = seal_column_blob(
            col_key,
            "known_vaults",
            &tag,
            SCHEMA_V2_VERSION,
            vault.as_str().as_bytes(),
        );
        exec_with(
            conn,
            "INSERT INTO known_vaults (vault_tag, vault) VALUES (?1, ?2)",
            vec![text(&tag), Value::Blob(kv_blob)],
        )
        .await
        .unwrap();

        let acct_blob = seal_column_blob(
            col_key,
            "accounts",
            "did:a",
            SCHEMA_V2_VERSION,
            &serde_json::to_vec(acct_records).unwrap(),
        );
        exec_with(
            conn,
            "INSERT INTO accounts (did, body) VALUES (?1, ?2)",
            vec![text("did:a"), Value::Blob(acct_blob)],
        )
        .await
        .unwrap();

        let rot_blob = seal_column_blob(
            col_key,
            "rotation_plans",
            vault.as_str(),
            SCHEMA_V2_VERSION,
            b"v2-rot-plan",
        );
        exec_with(
            conn,
            "INSERT INTO rotation_plans (vault, plan) VALUES (?1, ?2)",
            vec![text(vault.as_str()), Value::Blob(rot_blob)],
        )
        .await
        .unwrap();
    }

    async fn seed_v2_db(
        path: &Path,
        key: &SymmetricKey,
        vault: &VaultRef,
        root_vk: &VerifyingKey,
        snapshot: &VaultSnapshot,
        acct_records: &AccountRecords,
    ) {
        let col_key = derive_column_key(key);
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
        for stmt in SCHEMA_V2_TABLES {
            exec_with(&conn, stmt, vec![]).await.unwrap();
        }
        seed_v2_trust_rows(&conn, &col_key, vault, root_vk).await;
        seed_v2_cache_rows(&conn, &col_key, vault, snapshot, acct_records).await;
        conn.pragma_update("user_version", SCHEMA_V2_VERSION)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn migrates_v2_database_to_v3_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2_to_v3.db");
        let key = SymmetricKey::generate();
        let vault = test_vault("v");
        let account = AccountKeys::generate();
        let root_vk = account.root().verifying_key();
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![dern_core::ports::RepoSnapshot {
                did: "did:a".into(),
                records: vec![],
                rev: Some("rev-v2".into()),
            }],
        };
        let acct_records = AccountRecords {
            root: Some(sign_root("did:a", &account, 99)),
            devices: vec![],
            revocations: vec![],
            root_rotations: vec![],
        };

        seed_v2_db(&path, &key, &vault, &root_vk, &snapshot, &acct_records).await;

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let uv_rows = rows_with(&store.conn, "PRAGMA user_version", vec![])
            .await
            .unwrap();
        assert_eq!(uv_rows[0][0], Value::Integer(SCHEMA_VERSION));

        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root_vk));
        assert_eq!(
            store.item_high_water(&vault).await.unwrap()["item-v2"],
            ItemMark {
                version: 7,
                epoch: 3,
                digest: [0x42; 32],
            }
        );
        assert_eq!(
            store.meta_high_water(&vault).await.unwrap(),
            Some((12, [0x66; 32]))
        );
        assert_eq!(
            store.revocations("did:a").await.unwrap(),
            BTreeSet::from([DeviceId("dev-v2".into())])
        );
        assert_eq!(store.cached_snapshot(&vault).await.unwrap(), Some(snapshot));
        assert_eq!(store.known_vaults().await.unwrap(), vec![vault.clone()]);
        assert_eq!(
            store.cached_account("did:a").await.unwrap().unwrap().root,
            acct_records.root
        );
        assert_eq!(
            store
                .pending_rotation_bytes(&vault)
                .await
                .unwrap()
                .as_ref()
                .map(|z| z.as_slice()),
            Some(b"v2-rot-plan".as_slice())
        );

        let pin_blob = cell_blob(
            &store.conn,
            "SELECT root_key FROM pins WHERE did = ?1",
            "did:a",
        )
        .await;
        assert!(
            open_column_blob(
                &store.col_key,
                "pins",
                "did:a",
                SCHEMA_V2_VERSION,
                &pin_blob
            )
            .is_err()
        );

        store
            .upsert_item_index(
                &vault,
                &[make_indexed_meta(&vault, 1, IndexFlags::default())],
            )
            .await
            .unwrap();
        assert_eq!(
            store
                .search_item_index(Some(&vault), "0001", false, false)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn failed_v2_migration_rolls_back_leaving_v2_intact() {
        let dir = tempfile::tempdir().unwrap();
        let bad_path = dir.path().join("bad_v2.db");
        let key = SymmetricKey::generate();
        let vault = test_vault("v");
        let account = AccountKeys::generate();
        let root_vk = account.root().verifying_key();
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![],
        };
        let acct_records = AccountRecords {
            root: Some(sign_root("did:a", &account, 99)),
            devices: vec![],
            revocations: vec![],
            root_rotations: vec![],
        };

        seed_v2_db(&bad_path, &key, &vault, &root_vk, &snapshot, &acct_records).await;
        {
            let hexkey = Zeroizing::new(hex(key.expose()));
            let db = turso::Builder::new_local(bad_path.to_str().unwrap())
                .experimental_encryption(true)
                .with_encryption(turso::EncryptionOpts {
                    cipher: "aegis256".into(),
                    hexkey: (*hexkey).clone(),
                })
                .build()
                .await
                .unwrap();
            let conn = db.connect().unwrap();
            exec_with(
                &conn,
                "UPDATE rotation_plans SET plan = ?1 WHERE vault = ?2",
                vec![Value::Blob(vec![0xff; 64]), text(vault.as_str())],
            )
            .await
            .unwrap();
        }
        assert!(TursoTrustStore::open(&bad_path, &key).await.is_err());

        let hexkey = Zeroizing::new(hex(key.expose()));
        let db = turso::Builder::new_local(bad_path.to_str().unwrap())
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
        assert_eq!(uv[0][0], Value::Integer(SCHEMA_V2_VERSION));
        let col_key = derive_column_key(&key);
        let original_pin =
            cell_blob(&conn, "SELECT root_key FROM pins WHERE did = ?1", "did:a").await;
        assert_eq!(
            open_column_blob(&col_key, "pins", "did:a", SCHEMA_V2_VERSION, &original_pin)
                .unwrap()
                .as_slice(),
            root_vk.as_slice()
        );
    }

    #[tokio::test]
    async fn generator_history_encrypts_orders_and_detects_tampering() {
        use dern_core::generate::GeneratedKind;
        use dern_core::ports::memory::MemoryTrust;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gen_hist.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let mem = MemoryTrust::default();

        let base = 1_700_000_000u64;
        let e1 = GeneratorHistoryEntry::new(
            "g-1",
            GeneratedKind::Password,
            Zeroizing::new("super-secret-generated-pw-1".to_owned()),
            Some("example.com".into()),
            base,
        );
        let e2 = GeneratorHistoryEntry::new(
            "g-2",
            GeneratedKind::Passphrase,
            Zeroizing::new("acorn-amber-ankle-apple".to_owned()),
            None,
            base + 100,
        );
        let e3 = GeneratorHistoryEntry::new(
            "g-3",
            GeneratedKind::ApiToken,
            Zeroizing::new("tok_live_secret_value".to_owned()),
            Some("api.example.com".into()),
            base + 100,
        );

        for entry in [&e1, &e2, &e3] {
            store.record_generated(entry).await.unwrap();
            mem.record_generated(entry).await.unwrap();
        }

        // Column blob and on-disk DB must not expose plaintext secret or domain.
        let raw_blob = cell_blob(
            &store.conn,
            "SELECT blob FROM generator_history WHERE id = ?1",
            "g-1",
        )
        .await;
        assert!(!raw_blob.windows(16).any(|w| w == b"super-secret-gen"));
        assert!(!raw_blob.windows(11).any(|w| w == b"example.com"));

        let listed_store = store.generated_history(base + 200, Some(2)).await.unwrap();
        let listed_mem = mem.generated_history(base + 200, Some(2)).await.unwrap();
        assert_eq!(listed_store, vec![e3.clone(), e2.clone()]);
        assert_eq!(listed_mem, vec![e3, e2]);

        // Tampering SQL created_at fails AEAD verification.
        exec_with(
            &store.conn,
            "UPDATE generator_history SET created_at = ?1 WHERE id = ?2",
            vec![int(base + 999).unwrap(), text("g-1")],
        )
        .await
        .unwrap();
        assert!(store.generated_history(base + 1000, None).await.is_err());

        // Restore g-1 created_at, then test row-swap across IDs fails AAD.
        exec_with(
            &store.conn,
            "UPDATE generator_history SET created_at = ?1 WHERE id = ?2",
            vec![int(base).unwrap(), text("g-1")],
        )
        .await
        .unwrap();
        let g2_blob = cell_blob(
            &store.conn,
            "SELECT blob FROM generator_history WHERE id = ?1",
            "g-2",
        )
        .await;
        exec_with(
            &store.conn,
            "UPDATE generator_history SET blob = ?1 WHERE id = ?2",
            vec![Value::Blob(g2_blob), text("g-1")],
        )
        .await
        .unwrap();
        assert!(store.generated_history(base + 1000, None).await.is_err());
    }

    #[tokio::test]
    async fn generator_history_auto_prunes_after_30_days_and_clears() {
        use dern_core::generate::GeneratedKind;
        use dern_core::ports::memory::MemoryTrust;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gen_hist_prune.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let mem = MemoryTrust::default();

        let base = 1_700_000_000u64;
        let e1 = GeneratorHistoryEntry::new(
            "g-1",
            GeneratedKind::Password,
            Zeroizing::new("first-secret".to_owned()),
            None,
            base,
        );
        let e2 = GeneratorHistoryEntry::new(
            "g-2",
            GeneratedKind::Passphrase,
            Zeroizing::new("second-secret".to_owned()),
            None,
            base + 100,
        );
        store.record_generated(&e1).await.unwrap();
        mem.record_generated(&e1).await.unwrap();
        store.record_generated(&e2).await.unwrap();
        mem.record_generated(&e2).await.unwrap();

        let e4 = GeneratorHistoryEntry::new(
            "g-4",
            GeneratedKind::Pin,
            Zeroizing::new("849201".to_owned()),
            None,
            base + GENERATOR_HISTORY_TTL_SECS + 50,
        );
        store.record_generated(&e4).await.unwrap();
        mem.record_generated(&e4).await.unwrap();

        let after_auto = store
            .generated_history(base + GENERATOR_HISTORY_TTL_SECS + 50, None)
            .await
            .unwrap();
        let after_mem = mem
            .generated_history(base + GENERATOR_HISTORY_TTL_SECS + 50, None)
            .await
            .unwrap();
        assert_eq!(after_auto, vec![e4.clone(), e2.clone()]);
        assert_eq!(after_mem, vec![e4, e2]);

        let pruned = store
            .prune_generated_history(base + GENERATOR_HISTORY_TTL_SECS + 1)
            .await
            .unwrap();
        assert_eq!(pruned, 1);
        assert_eq!(store.generated_history(0, None).await.unwrap().len(), 1);

        store.clear_generated_history().await.unwrap();
        mem.clear_generated_history().await.unwrap();
        assert_eq!(store.generated_history(0, None).await.unwrap(), []);
        assert_eq!(mem.generated_history(0, None).await.unwrap(), []);
    }

    async fn seed_v3_only_rows(conn: &turso::Connection, col_key: &SymmetricKey, vault: &VaultRef) {
        let seal_v3 = |table: &str, row_key: &str, data: &[u8]| {
            seal_column_blob(col_key, table, row_key, SCHEMA_V3_VERSION, data)
        };
        let meta = make_indexed_meta(vault, 7, IndexFlags::default());
        let idx_rk = composite_row_key(vault.as_str(), &meta.item_id);
        exec_with(
            conn,
            "INSERT INTO item_index (vault, item_id, updated_at, blob) VALUES (?1, ?2, ?3, ?4)",
            vec![
                text(vault.as_str()),
                text(&meta.item_id),
                int(meta.updated_at).unwrap(),
                Value::Blob(seal_v3(
                    "item_index",
                    &idx_rk,
                    &serde_json::to_vec(&meta).unwrap(),
                )),
            ],
        )
        .await
        .unwrap();

        let pending = make_pending_write(
            "w-v3",
            vault,
            "item-v3",
            dern_core::ports::OfflineWriteOp::Trash,
            1_700_000_123,
        );
        exec_with(
            conn,
            "INSERT INTO write_outbox (id, vault, item_id, created_at, blob) VALUES (?1, ?2, ?3, ?4, ?5)",
            vec![
                text(&pending.id),
                text(vault.as_str()),
                text(&pending.item_id),
                int(pending.created_at).unwrap(),
                Value::Blob(seal_v3(
                    "write_outbox",
                    &pending.id,
                    &serde_json::to_vec(&pending).unwrap(),
                )),
            ],
        )
        .await
        .unwrap();

        let cursor = SyncCursor {
            vault: vault.clone(),
            repo_did: "did:a".into(),
            rev: Some("rev-v3".into()),
            last_rkeys: BTreeMap::new(),
            updated_at: 888,
        };
        let cur_rk = composite_row_key(vault.as_str(), "did:a");
        exec_with(
            conn,
            "INSERT INTO sync_cursors (vault, repo_did, blob) VALUES (?1, ?2, ?3)",
            vec![
                text(vault.as_str()),
                text("did:a"),
                Value::Blob(seal_v3(
                    "sync_cursors",
                    &cur_rk,
                    &serde_json::to_vec(&cursor).unwrap(),
                )),
            ],
        )
        .await
        .unwrap();
    }

    async fn seed_v3_db(
        path: &Path,
        key: &SymmetricKey,
        vault: &VaultRef,
        root_vk: &VerifyingKey,
        snapshot: &VaultSnapshot,
        acct_records: &AccountRecords,
    ) {
        let col_key = derive_column_key(key);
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
        for stmt in SCHEMA_V2_TABLES.iter().chain(SCHEMA_V3_ONLY_TABLES.iter()) {
            exec_with(&conn, stmt, vec![]).await.unwrap();
        }
        let seal_v3 = |table: &str, row_key: &str, data: &[u8]| {
            seal_column_blob(&col_key, table, row_key, SCHEMA_V3_VERSION, data)
        };
        exec_with(
            &conn,
            "INSERT INTO pins (did, root_key) VALUES (?1, ?2)",
            vec![
                text("did:a"),
                Value::Blob(seal_v3("pins", "did:a", root_vk.as_slice())),
            ],
        )
        .await
        .unwrap();
        exec_with(
            &conn,
            "INSERT INTO snapshots (vault, body) VALUES (?1, ?2)",
            vec![
                text(vault.as_str()),
                Value::Blob(seal_v3(
                    "snapshots",
                    vault.as_str(),
                    &serde_json::to_vec(snapshot).unwrap(),
                )),
            ],
        )
        .await
        .unwrap();
        exec_with(
            &conn,
            "INSERT INTO accounts (did, body) VALUES (?1, ?2)",
            vec![
                text("did:a"),
                Value::Blob(seal_v3(
                    "accounts",
                    "did:a",
                    &serde_json::to_vec(acct_records).unwrap(),
                )),
            ],
        )
        .await
        .unwrap();
        seed_v3_only_rows(&conn, &col_key, vault).await;
        conn.pragma_update("user_version", SCHEMA_V3_VERSION)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn migrates_v3_database_to_v4_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v3_to_v4.db");
        let key = SymmetricKey::generate();
        let vault = test_vault("v3");
        let account = AccountKeys::generate();
        let root_vk = account.root().verifying_key();
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![dern_core::ports::RepoSnapshot {
                did: "did:a".into(),
                records: vec![],
                rev: Some("rev-v3".into()),
            }],
        };
        let acct_records = AccountRecords {
            root: Some(sign_root("did:a", &account, 101)),
            devices: vec![],
            revocations: vec![],
            root_rotations: vec![],
        };

        seed_v3_db(&path, &key, &vault, &root_vk, &snapshot, &acct_records).await;

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        let uv_rows = rows_with(&store.conn, "PRAGMA user_version", vec![])
            .await
            .unwrap();
        assert_eq!(uv_rows[0][0], Value::Integer(SCHEMA_VERSION));

        assert_eq!(store.pinned_root("did:a").await.unwrap(), Some(root_vk));
        assert_eq!(store.cached_snapshot(&vault).await.unwrap(), Some(snapshot));
        assert_eq!(
            store
                .search_item_index(Some(&vault), "0007", false, false)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.pending_writes(None).await.unwrap().len(), 1);
        assert_eq!(
            store
                .sync_cursor(&vault, "did:a")
                .await
                .unwrap()
                .unwrap()
                .rev
                .as_deref(),
            Some("rev-v3")
        );

        let cur_blob = rows_with(
            &store.conn,
            "SELECT blob FROM sync_cursors WHERE vault = ?1 AND repo_did = 'did:a'",
            vec![text(vault.as_str())],
        )
        .await
        .unwrap()[0][0]
            .clone();
        let cur_rk = composite_row_key(vault.as_str(), "did:a");
        assert!(
            open_column_blob(
                &store.col_key,
                "sync_cursors",
                &cur_rk,
                SCHEMA_V3_VERSION,
                &as_blob(&cur_blob).unwrap()
            )
            .is_err()
        );

        let entry = GeneratorHistoryEntry::new(
            "g-v4",
            dern_core::generate::GeneratedKind::Password,
            Zeroizing::new("post-migration-secret".into()),
            None,
            1_700_000_500,
        );
        store.record_generated(&entry).await.unwrap();
        assert_eq!(
            store.generated_history(1_700_000_500, None).await.unwrap(),
            vec![entry]
        );
    }

    #[tokio::test]
    async fn failed_v3_migration_rolls_back_leaving_v3_intact() {
        let dir = tempfile::tempdir().unwrap();
        let bad_path = dir.path().join("bad_v3.db");
        let key = SymmetricKey::generate();
        let vault = test_vault("v3bad");
        let account = AccountKeys::generate();
        let root_vk = account.root().verifying_key();
        let snapshot = VaultSnapshot {
            vault: vault.clone(),
            repos: vec![],
        };
        let acct_records = AccountRecords {
            root: Some(sign_root("did:a", &account, 101)),
            devices: vec![],
            revocations: vec![],
            root_rotations: vec![],
        };

        seed_v3_db(&bad_path, &key, &vault, &root_vk, &snapshot, &acct_records).await;
        {
            let hexkey = Zeroizing::new(hex(key.expose()));
            let db = turso::Builder::new_local(bad_path.to_str().unwrap())
                .experimental_encryption(true)
                .with_encryption(turso::EncryptionOpts {
                    cipher: "aegis256".into(),
                    hexkey: (*hexkey).clone(),
                })
                .build()
                .await
                .unwrap();
            let conn = db.connect().unwrap();
            exec_with(
                &conn,
                "UPDATE sync_cursors SET blob = ?1 WHERE vault = ?2 AND repo_did = 'did:a'",
                vec![Value::Blob(vec![0xff; 64]), text(vault.as_str())],
            )
            .await
            .unwrap();
        }
        assert!(TursoTrustStore::open(&bad_path, &key).await.is_err());

        let hexkey = Zeroizing::new(hex(key.expose()));
        let db = turso::Builder::new_local(bad_path.to_str().unwrap())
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
        assert_eq!(uv[0][0], Value::Integer(SCHEMA_V3_VERSION));
        let col_key = derive_column_key(&key);
        let original_pin =
            cell_blob(&conn, "SELECT root_key FROM pins WHERE did = ?1", "did:a").await;
        assert_eq!(
            open_column_blob(&col_key, "pins", "did:a", SCHEMA_V3_VERSION, &original_pin)
                .unwrap()
                .as_slice(),
            root_vk.as_slice()
        );
    }

    async fn seed_vault_cache_for_travel(store: &TursoTrustStore, v: &VaultRef) {
        use dern_core::item::{ItemPlaintext, ItemType};
        use dern_core::ports::OfflineWriteOp;

        store
            .cache_snapshot(&VaultSnapshot {
                vault: v.clone(),
                repos: vec![],
            })
            .await
            .unwrap();
        store
            .upsert_item_index(v, &[make_indexed_meta(v, 1, IndexFlags::default())])
            .await
            .unwrap();
        store
            .enqueue_write(&make_pending_write(
                &format!("w-{}", v.skey()),
                v,
                "i-1",
                OfflineWriteOp::Upsert(ItemPlaintext::new(
                    "entry",
                    ItemType::parse("#Login").unwrap(),
                )),
                100,
            ))
            .await
            .unwrap();
        store
            .save_sync_cursor(&SyncCursor {
                vault: v.clone(),
                repo_did: "did:a".into(),
                rev: Some("rev-1".into()),
                last_rkeys: BTreeMap::new(),
                updated_at: 100,
            })
            .await
            .unwrap();
        store.save_rotation_bytes(v, b"rot-secret").await.unwrap();
    }

    fn wal_len(path: &Path) -> u64 {
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        std::fs::metadata(&wal).map_or(0, |metadata| metadata.len())
    }

    fn files_hold(path: &Path, needle: &[u8]) -> bool {
        ["", "-wal"].iter().any(|suffix| {
            let mut file = path.as_os_str().to_owned();
            file.push(suffix);
            std::fs::read(&file)
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
        })
    }

    #[tokio::test]
    async fn scrub_free_space_removes_deleted_rows_from_the_files() {
        // An unencrypted database, so the files can be searched for the
        // deleted content; the store's own files are page-encrypted.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plain.db");
        let db = turso::Builder::new_local(path.to_str().unwrap())
            .experimental_vacuum(true)
            .build()
            .await
            .unwrap();
        let conn = db.connect().unwrap();
        exec_with(
            &conn,
            "CREATE TABLE cache (vault TEXT PRIMARY KEY, body BLOB)",
            vec![],
        )
        .await
        .unwrap();
        let needle = b"dern-travel-residue-marker-0123456789".to_vec();
        for (vault, fill) in [("keep", 1u8), ("purge", 2u8)] {
            let mut body = vec![fill; 6000];
            body.extend_from_slice(&needle);
            body.push(fill);
            exec_with(
                &conn,
                "INSERT INTO cache (vault, body) VALUES (?1, ?2)",
                vec![text(vault), Value::Blob(body)],
            )
            .await
            .unwrap();
        }
        exec_with(&conn, "PRAGMA wal_checkpoint(TRUNCATE)", vec![])
            .await
            .unwrap();
        exec_with(
            &conn,
            "UPDATE cache SET body = zeroblob(10) WHERE vault = 'keep'",
            vec![],
        )
        .await
        .unwrap();
        exec_with(&conn, "DELETE FROM cache WHERE vault = 'purge'", vec![])
            .await
            .unwrap();
        assert!(
            files_hold(&path, &needle),
            "plain DELETE left no residue to scrub"
        );

        scrub_free_space(&conn).await.unwrap();
        assert!(!files_hold(&path, &needle));
        assert_eq!(wal_len(&path), 0);
    }

    #[tokio::test]
    async fn purges_scrub_the_encrypted_store_and_keep_it_usable() {
        use dern_core::travel::{TravelModePolicy, TravelModeState};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scrub.db");
        let key = SymmetricKey::generate();
        let safe_v = test_vault("safe");
        let work_v = test_vault("work");
        let side_v = test_vault("side");

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        seed_vault_cache_for_travel(&store, &safe_v).await;
        seed_vault_cache_for_travel(&store, &work_v).await;
        seed_vault_cache_for_travel(&store, &side_v).await;
        let work_snapshot = cell_blob(
            &store.conn,
            "SELECT body FROM snapshots WHERE vault = ?1",
            work_v.as_str(),
        )
        .await;
        let side_snapshot = cell_blob(
            &store.conn,
            "SELECT body FROM snapshots WHERE vault = ?1",
            side_v.as_str(),
        )
        .await;
        assert!(!work_snapshot.is_empty() && !side_snapshot.is_empty());

        store.purge_vault_data(&side_v).await.unwrap();
        assert_eq!(wal_len(&path), 0);

        let state = TravelModeState {
            enabled: true,
            policy: TravelModePolicy::from_safe_vaults([safe_v.clone()]),
            updated_at: 500,
            enabled_at: Some(500),
            ..TravelModeState::default()
        };
        let purged = store.enable_travel_mode_and_purge(&state).await.unwrap();
        assert_eq!(purged, vec![work_v.clone()]);
        assert_eq!(wal_len(&path), 0);
        assert!(store.cached_snapshot(&safe_v).await.unwrap().is_some());

        drop(store);
        let reopened = TursoTrustStore::open(&path, &key).await.unwrap();
        assert!(reopened.cached_snapshot(&safe_v).await.unwrap().is_some());
        assert!(reopened.cached_snapshot(&work_v).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn travel_mode_persists_encrypted_and_atomically_purges_excluded_vaults() {
        use dern_core::travel::{TravelModePolicy, TravelModeState};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("travel.db");
        let key = SymmetricKey::generate();
        let safe_v = test_vault("safe");
        let work_v = test_vault("work");

        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        store
            .pin_root("did:a", &MlDsaKey::generate().verifying_key())
            .await
            .unwrap();
        store
            .set_item_high_water(&work_v, &BTreeMap::from([("i-1".into(), mark(4, 2))]))
            .await
            .unwrap();
        store
            .set_meta_high_water(&work_v, (9, [0x44; 32]))
            .await
            .unwrap();
        seed_vault_cache_for_travel(&store, &safe_v).await;
        seed_vault_cache_for_travel(&store, &work_v).await;

        let state = TravelModeState {
            enabled: true,
            policy: TravelModePolicy::from_safe_vaults([safe_v.clone()]),
            updated_at: 500,
            enabled_at: Some(500),
            ..TravelModeState::default()
        };
        let purged = store.enable_travel_mode_and_purge(&state).await.unwrap();
        assert_eq!(purged, vec![work_v.clone()]);

        assert!(store.cached_snapshot(&safe_v).await.unwrap().is_some());
        assert!(store.cached_snapshot(&work_v).await.unwrap().is_none());
        assert_eq!(
            store
                .search_item_index(None, "Service", true, true)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(store.pending_writes(None).await.unwrap().len(), 1);
        assert!(store.sync_cursor(&work_v, "did:a").await.unwrap().is_none());
        assert!(
            store
                .pending_rotation_bytes(&work_v)
                .await
                .unwrap()
                .is_none()
        );
        assert!(store.pinned_root("did:a").await.unwrap().is_some());
        assert_eq!(
            store.item_high_water(&work_v).await.unwrap()["i-1"],
            mark(4, 2)
        );
        assert_eq!(
            store.meta_high_water(&work_v).await.unwrap(),
            Some((9, [0x44; 32]))
        );

        let mut raw_blob = cell_blob(
            &store.conn,
            "SELECT blob FROM travel_state WHERE id = ?1",
            "device",
        )
        .await;
        assert!(!raw_blob.windows(4).any(|w| w == b"safe"));
        *raw_blob.last_mut().unwrap() ^= 0x01;
        exec_with(
            &store.conn,
            "UPDATE travel_state SET blob = ?1 WHERE id = 'device'",
            vec![Value::Blob(raw_blob)],
        )
        .await
        .unwrap();
        assert!(store.travel_state().await.is_err());
    }

    #[tokio::test]
    async fn a_sync_in_flight_cannot_write_back_a_vault_another_process_purged() {
        use dern_core::item::{ItemPlaintext, ItemType};
        use dern_core::ports::OfflineWriteOp;
        use dern_core::travel::{TravelModePolicy, TravelModeState};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("travel-race.db");
        let key = SymmetricKey::generate();
        let safe_v = test_vault("safe");
        let work_v = test_vault("work");
        // The agent and the CLI each open the same store.
        let agent = TursoTrustStore::open(&path, &key).await.unwrap();
        let cli = TursoTrustStore::open(&path, &key).await.unwrap();
        seed_vault_cache_for_travel(&agent, &work_v).await;

        let state = TravelModeState {
            enabled: true,
            policy: TravelModePolicy::from_safe_vaults([safe_v.clone()]),
            updated_at: 500,
            enabled_at: Some(500),
            ..TravelModeState::default()
        };
        assert_eq!(
            cli.enable_travel_mode_and_purge(&state).await.unwrap(),
            vec![work_v.clone()]
        );

        // The agent's sync of the excluded vault finishes after the purge.
        let snapshot = VaultSnapshot {
            vault: work_v.clone(),
            repos: vec![],
        };
        assert!(matches!(
            agent.cache_snapshot(&snapshot).await,
            Err(Error::TravelModeActive { .. })
        ));
        assert!(matches!(
            agent
                .upsert_item_index(
                    &work_v,
                    &[make_indexed_meta(&work_v, 1, IndexFlags::default())]
                )
                .await,
            Err(Error::TravelModeActive { .. })
        ));
        assert!(matches!(
            agent
                .save_sync_cursor(&SyncCursor {
                    vault: work_v.clone(),
                    repo_did: "did:a".into(),
                    rev: Some("rev-2".into()),
                    last_rkeys: BTreeMap::new(),
                    updated_at: 600,
                })
                .await,
            Err(Error::TravelModeActive { .. })
        ));
        // An offline write or a rotation that saves its plan after the
        // purge must not write the pending item or the new key back either.
        assert!(matches!(
            agent
                .enqueue_write(&make_pending_write(
                    "w-late",
                    &work_v,
                    "i-1",
                    OfflineWriteOp::Upsert(ItemPlaintext::new(
                        "entry",
                        ItemType::parse("#Login").unwrap(),
                    )),
                    600,
                ))
                .await,
            Err(Error::TravelModeActive { .. })
        ));
        let rotation = Rotation::plan(
            work_v.clone(),
            [0; 32],
            1,
            BTreeMap::new(),
            BTreeMap::new(),
            vec![],
            false,
        );
        assert!(matches!(
            agent.save_rotation(&work_v, &rotation).await,
            Err(Error::TravelModeActive { .. })
        ));
        assert_eq!(cli.pending_writes(Some(&work_v)).await.unwrap().len(), 0);
        assert!(cli.pending_rotation(&work_v).await.unwrap().is_none());
        assert!(cli.cached_snapshot(&work_v).await.unwrap().is_none());
        assert!(cli.sync_cursor(&work_v, "did:a").await.unwrap().is_none());
        assert_eq!(
            cli.search_item_index(None, "Service", true, true)
                .await
                .unwrap()
                .len(),
            0
        );

        // A safe vault still syncs.
        agent
            .cache_snapshot(&VaultSnapshot {
                vault: safe_v.clone(),
                repos: vec![],
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn v4_db_without_travel_state_upgrades_additively_without_bumping_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy_v4.db");
        let key = SymmetricKey::generate();
        {
            let store = TursoTrustStore::open(&path, &key).await.unwrap();
            exec_with(&store.conn, "DROP TABLE travel_state", vec![])
                .await
                .unwrap();
        }
        let reopened = TursoTrustStore::open(&path, &key).await.unwrap();
        assert!(!reopened.travel_state().await.unwrap().enabled);
        let uv_rows = rows_with(&reopened.conn, "PRAGMA user_version", vec![])
            .await
            .unwrap();
        assert_eq!(uv_rows[0][0], Value::Integer(SCHEMA_VERSION));
    }

    #[tokio::test]
    async fn turso_trust_store_satisfies_all_sub_traits_and_blanket_trust_store() {
        use dern_core::ports::TrustStore;
        fn assert_trust_store<T: TrustStore>(_: &T) {}
        async fn check_pin<S: PinStore>(s: &S, did: &str) -> Option<VerifyingKey> {
            s.pinned_root(did).await.unwrap()
        }
        async fn check_rollback<S: RollbackStore>(s: &S, vault: &VaultRef) -> usize {
            s.item_high_water(vault).await.unwrap().len()
        }
        async fn check_cache<S: VaultCacheStore>(s: &S) -> Vec<VaultRef> {
            s.known_vaults().await.unwrap()
        }
        async fn check_outbox<S: OutboxStore>(s: &S) -> Vec<PendingWrite> {
            s.pending_writes(None).await.unwrap()
        }
        async fn check_rot<S: RotationStore>(s: &S, vault: &VaultRef) -> Option<Rotation> {
            s.pending_rotation(vault).await.unwrap()
        }
        async fn check_gen<S: GeneratorHistoryStore>(s: &S) -> Vec<GeneratorHistoryEntry> {
            s.generated_history(100, None).await.unwrap()
        }
        async fn check_travel<S: TravelStore>(s: &S) -> TravelModeState {
            s.travel_state().await.unwrap()
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("subtraits.db");
        let key = SymmetricKey::generate();
        let store = TursoTrustStore::open(&path, &key).await.unwrap();
        assert_trust_store(&store);

        let vault = test_vault("sub");
        let vk = MlDsaKey::generate().verifying_key();
        PinStore::pin_root(&store, "did:sub", &vk).await.unwrap();
        assert_eq!(check_pin(&store, "did:sub").await, Some(vk));
        assert_eq!(check_rollback(&store, &vault).await, 0);
        VaultCacheStore::remember_vault(&store, &vault)
            .await
            .unwrap();
        assert_eq!(check_cache(&store).await, vec![vault.clone()]);
        assert_eq!(check_outbox(&store).await, Vec::new());
        assert!(check_rot(&store, &vault).await.is_none());
        assert_eq!(check_gen(&store).await, Vec::new());
        assert!(!check_travel(&store).await.enabled);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn open_refuses_symlinks_for_db_sidecars_and_state_dir() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("outside");
        std::fs::write(&target, b"victim").unwrap();
        let key = SymmetricKey::generate();

        let sym_db = dir.path().join("sym.db");
        symlink(&target, &sym_db).unwrap();
        assert!(TursoTrustStore::open(&sym_db, &key).await.is_err());

        let sym_wal_db = dir.path().join("sym_wal.db");
        symlink(&target, format!("{}-wal", sym_wal_db.display())).unwrap();
        assert!(TursoTrustStore::open(&sym_wal_db, &key).await.is_err());

        let real_dir = dir.path().join("real-dir");
        std::fs::create_dir(&real_dir).unwrap();
        let sym_dir = dir.path().join("sym-dir");
        symlink(&real_dir, &sym_dir).unwrap();
        assert!(
            TursoTrustStore::open(&sym_dir.join("trust.db"), &key)
                .await
                .is_err()
        );
    }
}
