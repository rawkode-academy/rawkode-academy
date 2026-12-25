//! The host side of the `tartan:ext` world for one call.

use std::sync::Arc;

use wasmtime::StoreLimits;

use crate::bindings::{builds, calls, effects, git, host, kv, sql, statements, types};
use crate::{
    Against, BuildAccess, GitAccess, SqlBackend, SqlRows, SqlValue, ToolCaller, check_statement,
};

/// Whether a call may change the installation's data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallKind {
    /// `provide-context`: SQL may only read, and effects and calls are refused.
    ReadOnly,
    /// `render`, `badges`, and a tool the manifest declares `access: "read"` called for
    /// someone who may only read: SQL may only read and effects are refused, but it may call
    /// other installations' tools, which the caller in its environment runs the same way.
    ReadTool,
    /// Every other export.
    ReadWrite,
}

/// Something a call asked for that the caller applies once the call has succeeded.
#[derive(Clone, Debug)]
pub enum Effect {
    /// Emit the event `kind` about `subject` with the JSON payload `data`.
    Emit {
        /// The event type, relative to the extension (`issue.created`).
        kind: String,
        /// What the event is about.
        subject: Option<types::EntityRef>,
        /// The JSON payload.
        data: String,
    },
    /// Call `on-timer` with `key` at `at_ms` (milliseconds since the Unix epoch).
    SetTimer {
        /// The timer's key; setting it again replaces it.
        key: String,
        /// When.
        at_ms: u64,
    },
    /// Move a branch of the installation's repository, then deliver `git.updated`.
    GitUpdate(git::UpdateRequest),
    /// Create a tag in the installation's repository, then deliver `git.tagged`.
    GitTag(git::TagRequest),
    /// Push the installation's repository to another Git host, then deliver `git.pushed`.
    GitPush(git::PushRequest),
    /// Copy a branch of another repository, then deliver `git.fetched`.
    GitFetch(git::FetchRequest),
    /// Let CI run for a fetched commit, then deliver `git.approved`.
    GitApprove(git::ApproveRequest),
    /// Start a pipeline on the default branch, then deliver `build.started`.
    BuildStart(BuildStart),
}

/// A pipeline to start, as `builds.start` and `builds.start-with` ask for it.
#[derive(Clone, Debug)]
pub struct BuildStart {
    /// The extension's name for it.
    pub job: String,
    /// The cuenv project.
    pub project: String,
    /// Its pipeline.
    pub pipeline: String,
    /// What the person chose for its inputs. The CI ledger checks them.
    pub inputs: Vec<(String, String)>,
}

impl From<builds::StartRequest> for BuildStart {
    fn from(request: builds::StartRequest) -> Self {
        Self {
            job: request.job,
            project: request.project,
            pipeline: request.pipeline,
            inputs: Vec::new(),
        }
    }
}

impl BuildStart {
    fn inputs_bytes(&self) -> usize {
        self.inputs
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum()
    }
}

/// The most bytes the inputs of one start may have together.
const BUILD_INPUTS_MAX_BYTES: usize = 64 * 1024;
/// The largest buffer `host.random` returns.
const RANDOM_MAX: u32 = 4096;
/// The most keys `kv.list-keys` returns.
const KV_LIST_MAX: u32 = 1000;
/// Maximum key size in bytes for `kv.put` / `kv.get` / `kv.delete`.
pub(crate) const KV_KEY_MAX_BYTES: usize = 1024;
/// Maximum value size in bytes for `kv.put`.
pub(crate) const KV_VALUE_MAX_BYTES: usize = 1024 * 1024;
/// Maximum length in bytes of one `host.log` message before truncation.
pub(crate) const LOG_MSG_MAX_BYTES: usize = 4096;
/// Maximum rows returned from a single `sql.exec` call.
pub(crate) const SQL_MAX_ROWS: usize = 10_000;
/// Maximum approximate bytes returned from a single `sql.exec` call.
pub(crate) const SQL_MAX_BYTES: usize = 8 * 1024 * 1024;
/// Maximum query length in bytes accepted by `sql.exec`.
pub(crate) const SQL_MAX_QUERY_BYTES: usize = 256 * 1024;
/// Maximum bind parameters accepted by `sql.exec`.
pub(crate) const SQL_MAX_PARAMS: usize = 1000;
/// Maximum buffered effects in a single extension call.
pub(crate) const EFFECTS_MAX_COUNT: usize = 256;
/// Maximum byte length of a single emitted effect payload.
pub(crate) const EFFECT_DATA_MAX_BYTES: usize = 256 * 1024;
/// Maximum total buffered effect bytes in a single extension call.
pub(crate) const EFFECTS_TOTAL_MAX_BYTES: usize = 2 * 1024 * 1024;
/// Maximum length in bytes of a branch update's job name and of a ref name.
const GIT_NAME_MAX_BYTES: usize = 512;
/// Maximum length in bytes of another repository's address.
const GIT_URL_MAX_BYTES: usize = 2048;
/// Maximum length in bytes of the message of a squash commit or a tag.
const GIT_MESSAGE_MAX_BYTES: usize = 64 * 1024;
/// Maximum length in bytes of a deploy key's name.
const DEPLOY_KEY_NAME_MAX_BYTES: usize = 32;
/// Maximum number of branch names a push may list.
const GIT_PUSH_MAX_BRANCHES: usize = 64;
/// Maximum length in bytes of a remote's host key.
const GIT_HOST_KEY_MAX_BYTES: usize = 2048;
/// The most commits one `git.commits` call lists.
const GIT_COMMITS_MAX: u32 = 500;
/// Maximum timer key length in bytes.
pub(crate) const TIMER_KEY_MAX_BYTES: usize = 256;

/// What a call's host functions reach.
pub(crate) struct HostState {
    pub(crate) sql: Arc<dyn SqlBackend>,
    pub(crate) config: String,
    /// Where the extension is installed, as JSON.
    pub(crate) installation: String,
    pub(crate) kind: CallKind,
    pub(crate) effects: Vec<Effect>,
    effects_bytes: usize,
    pub(crate) limits: StoreLimits,
    /// Names the installation in logs.
    pub(crate) label: String,
    /// Calls other installations' tools; `None` where calls are not offered.
    pub(crate) caller: Option<Arc<dyn ToolCaller>>,
    /// Reads and moves the repository's refs; `None` where that is not offered.
    pub(crate) git: Option<Arc<dyn GitAccess>>,
    /// Lists and starts pipelines; `None` where that is not offered.
    pub(crate) builds: Option<Arc<dyn BuildAccess>>,
    pub(crate) statements: Option<Arc<dyn crate::StatementVerifier>>,
    kv_ready: bool,
    /// Whether the call asked about commits the repository doesn't have.
    pub(crate) missing_commits: bool,
}

impl HostState {
    pub(crate) fn new(
        sql: Arc<dyn SqlBackend>,
        config: String,
        kind: CallKind,
        limits: StoreLimits,
        label: String,
        caller: Option<Arc<dyn ToolCaller>>,
        git: Option<Arc<dyn GitAccess>>,
    ) -> Self {
        Self {
            sql,
            config,
            installation: "{}".to_owned(),
            kind,
            effects: Vec::new(),
            effects_bytes: 0,
            limits,
            label,
            caller,
            git,
            builds: None,
            statements: None,
            kv_ready: false,
            missing_commits: false,
        }
    }

    fn read_only(&self) -> bool {
        matches!(self.kind, CallKind::ReadOnly | CallKind::ReadTool)
    }

    /// Runs a host KV read without ever executing DDL. When `_tartan_kv` does not exist yet,
    /// returns `Ok(None)` so read-only calls stay strictly read-only.
    async fn host_kv_read(
        &self,
        query: &str,
        params: Vec<SqlValue>,
    ) -> wasmtime::Result<Option<SqlRows>> {
        let result = if self.read_only() {
            self.sql.exec_read_only(query, params).await
        } else {
            self.sql.exec(query, params).await
        };
        match result {
            Ok(rows) => Ok(Some(rows)),
            Err(error) if is_missing_kv_table(&error) => Ok(None),
            Err(error) => Err(wasmtime::Error::from_anyhow(error)),
        }
    }

    /// Runs a host KV write (only reachable in read-write calls), creating `_tartan_kv` on first
    /// write if the actor has not created it yet.
    async fn host_kv_write(
        &mut self,
        query: &str,
        params: Vec<SqlValue>,
    ) -> wasmtime::Result<SqlRows> {
        if !self.kv_ready {
            self.sql
                .exec(
                    "CREATE TABLE IF NOT EXISTS _tartan_kv (key TEXT PRIMARY KEY, value BLOB NOT NULL)",
                    Vec::new(),
                )
                .await
                .map_err(wasmtime::Error::from_anyhow)?;
            self.kv_ready = true;
        }
        self.sql
            .exec(query, params)
            .await
            .map_err(wasmtime::Error::from_anyhow)
    }
}

fn is_missing_kv_table(error: &anyhow::Error) -> bool {
    let text = format!("{error:#}").to_ascii_lowercase();
    text.contains("no such table") && text.contains("_tartan_kv")
}

/// Truncates `msg` to at most `max_bytes` on a UTF-8 character boundary.
fn truncate_utf8(msg: &str, max_bytes: usize) -> &str {
    if msg.len() <= max_bytes {
        return msg;
    }
    let mut end = max_bytes;
    while end > 0 && !msg.is_char_boundary(end) {
        end -= 1;
    }
    &msg[..end]
}

/// Milliseconds since the Unix epoch.
pub(crate) fn now_ms() -> i64 {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

impl types::Host for HostState {}

impl sql::Host for HostState {
    async fn exec(
        &mut self,
        query: String,
        params: Vec<sql::Value>,
    ) -> wasmtime::Result<Result<sql::Rows, types::Error>> {
        if query.len() > SQL_MAX_QUERY_BYTES {
            return Ok(Err(types::Error::Invalid(format!(
                "query exceeds {SQL_MAX_QUERY_BYTES} bytes"
            ))));
        }
        if params.len() > SQL_MAX_PARAMS {
            return Ok(Err(types::Error::Invalid(format!(
                "query has more than {SQL_MAX_PARAMS} parameters"
            ))));
        }
        if let Some(reason) = check_statement(&query, self.read_only()) {
            return Ok(Err(types::Error::Denied(reason.to_owned())));
        }
        let params = params.into_iter().map(from_wit).collect();
        let result = if self.read_only() {
            self.sql.exec_read_only(&query, params).await
        } else {
            self.sql.exec(&query, params).await
        };
        match result {
            Ok(rows) => {
                if rows.values.len() > SQL_MAX_ROWS {
                    return Ok(Err(types::Error::Invalid(format!(
                        "query returned more than {SQL_MAX_ROWS} rows"
                    ))));
                }
                if rows.approx_bytes() > SQL_MAX_BYTES {
                    return Ok(Err(types::Error::Invalid(format!(
                        "query result exceeds {SQL_MAX_BYTES} bytes"
                    ))));
                }
                Ok(Ok(sql::Rows {
                    columns: rows.columns,
                    values: rows
                        .values
                        .into_iter()
                        .map(|row| row.into_iter().map(to_wit).collect())
                        .collect(),
                    rows_written: rows.rows_written,
                }))
            }
            Err(error) => Ok(Err(types::Error::Invalid(format!("{error:#}")))),
        }
    }
}

fn from_wit(value: sql::Value) -> SqlValue {
    match value {
        sql::Value::Null => SqlValue::Null,
        sql::Value::Integer(v) => SqlValue::Integer(v),
        sql::Value::Real(v) => SqlValue::Real(v),
        sql::Value::Text(v) => SqlValue::Text(v),
        sql::Value::Blob(v) => SqlValue::Blob(v),
    }
}

fn to_wit(value: SqlValue) -> sql::Value {
    match value {
        SqlValue::Null => sql::Value::Null,
        SqlValue::Integer(v) => sql::Value::Integer(v),
        SqlValue::Real(v) => sql::Value::Real(v),
        SqlValue::Text(v) => sql::Value::Text(v),
        SqlValue::Blob(v) => sql::Value::Blob(v),
    }
}

impl kv::Host for HostState {
    async fn get(&mut self, key: String) -> wasmtime::Result<Option<Vec<u8>>> {
        if key.len() > KV_KEY_MAX_BYTES {
            wasmtime::bail!("kv.get key exceeds {KV_KEY_MAX_BYTES} bytes");
        }
        let Some(rows) = self
            .host_kv_read(
                "SELECT value FROM _tartan_kv WHERE key = ?",
                vec![SqlValue::Text(key)],
            )
            .await?
        else {
            return Ok(None);
        };
        Ok(
            match rows
                .values
                .into_iter()
                .next()
                .and_then(|row| row.into_iter().next())
            {
                Some(SqlValue::Blob(value)) => Some(value),
                _ => None,
            },
        )
    }

    async fn put(&mut self, key: String, value: Vec<u8>) -> wasmtime::Result<()> {
        if self.read_only() {
            wasmtime::bail!("kv.put in a read-only call");
        }
        if key.len() > KV_KEY_MAX_BYTES {
            wasmtime::bail!("kv.put key exceeds {KV_KEY_MAX_BYTES} bytes");
        }
        if value.len() > KV_VALUE_MAX_BYTES {
            wasmtime::bail!("kv.put value exceeds {KV_VALUE_MAX_BYTES} bytes");
        }
        self.host_kv_write(
            "INSERT INTO _tartan_kv (key, value) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            vec![SqlValue::Text(key), SqlValue::Blob(value)],
        )
        .await?;
        Ok(())
    }

    async fn delete(&mut self, key: String) -> wasmtime::Result<bool> {
        if self.read_only() {
            wasmtime::bail!("kv.delete in a read-only call");
        }
        if key.len() > KV_KEY_MAX_BYTES {
            wasmtime::bail!("kv.delete key exceeds {KV_KEY_MAX_BYTES} bytes");
        }
        let rows = self
            .host_kv_write(
                "DELETE FROM _tartan_kv WHERE key = ?",
                vec![SqlValue::Text(key)],
            )
            .await?;
        Ok(rows.rows_written > 0)
    }

    async fn list_keys(&mut self, prefix: String, limit: u32) -> wasmtime::Result<Vec<String>> {
        if prefix.len() > KV_KEY_MAX_BYTES {
            wasmtime::bail!("kv.list-keys prefix exceeds {KV_KEY_MAX_BYTES} bytes");
        }
        // `prefix` is matched with substr, not LIKE, so `%` and `_` in it are literal.
        let Some(rows) = self
            .host_kv_read(
                "SELECT key FROM _tartan_kv WHERE substr(key, 1, length(?1)) = ?1 ORDER BY key LIMIT ?2",
                vec![
                    SqlValue::Text(prefix),
                    SqlValue::Integer(i64::from(limit.min(KV_LIST_MAX))),
                ],
            )
            .await?
        else {
            return Ok(Vec::new());
        };
        Ok(rows
            .values
            .into_iter()
            .filter_map(|row| match row.into_iter().next() {
                Some(SqlValue::Text(key)) => Some(key),
                _ => None,
            })
            .collect())
    }
}

impl host::Host for HostState {
    async fn log(&mut self, level: host::Level, msg: String) -> wasmtime::Result<()> {
        let installation = self.label.as_str();
        let truncated = msg.len() > LOG_MSG_MAX_BYTES;
        let msg = truncate_utf8(&msg, LOG_MSG_MAX_BYTES);
        let formatted: std::borrow::Cow<'_, str> = if truncated {
            std::borrow::Cow::Owned(format!("{msg}... [truncated]"))
        } else {
            std::borrow::Cow::Borrowed(msg)
        };
        match level {
            host::Level::Debug => {
                tracing::debug!(
                    target: "tartan_extension",
                    extension_id = installation,
                    installation,
                    extension_level = "debug",
                    message = %formatted,
                );
            }
            host::Level::Info => {
                tracing::info!(
                    target: "tartan_extension",
                    extension_id = installation,
                    installation,
                    extension_level = "info",
                    message = %formatted,
                );
            }
            host::Level::Warn => {
                tracing::warn!(
                    target: "tartan_extension",
                    extension_id = installation,
                    installation,
                    extension_level = "warn",
                    message = %formatted,
                );
            }
            host::Level::Error => {
                tracing::error!(
                    target: "tartan_extension",
                    extension_id = installation,
                    installation,
                    extension_level = "error",
                    message = %formatted,
                );
            }
        }
        Ok(())
    }

    async fn config(&mut self) -> wasmtime::Result<String> {
        Ok(self.config.clone())
    }

    async fn installation(&mut self) -> wasmtime::Result<String> {
        Ok(self.installation.clone())
    }

    async fn now_ms(&mut self) -> wasmtime::Result<u64> {
        Ok(u64::try_from(now_ms()).unwrap_or_default())
    }

    async fn random(&mut self, len: u32) -> wasmtime::Result<Vec<u8>> {
        let mut bytes = vec![0; usize::try_from(len.min(RANDOM_MAX))?];
        getrandom::fill(&mut bytes).map_err(|error| wasmtime::Error::msg(error.to_string()))?;
        Ok(bytes)
    }

    async fn ulid(&mut self) -> wasmtime::Result<String> {
        Ok(ulid::Ulid::new().to_string().to_lowercase())
    }
}

impl effects::Host for HostState {
    async fn emit(
        &mut self,
        kind: String,
        subject: Option<types::EntityRef>,
        data: String,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        if self.effects.len() >= EFFECTS_MAX_COUNT {
            return Ok(Err(types::Error::Invalid(format!(
                "call exceeded maximum of {EFFECTS_MAX_COUNT} effects"
            ))));
        }
        if data.len() > EFFECT_DATA_MAX_BYTES {
            return Ok(Err(types::Error::Invalid(format!(
                "effect payload exceeds {EFFECT_DATA_MAX_BYTES} bytes"
            ))));
        }
        let added = kind.len().saturating_add(data.len()).saturating_add(
            subject
                .as_ref()
                .map_or(0, |s| s.kind.len().saturating_add(s.id.len())),
        );
        if self.effects_bytes.saturating_add(added) > EFFECTS_TOTAL_MAX_BYTES {
            return Ok(Err(types::Error::Invalid(format!(
                "buffered effects exceed {EFFECTS_TOTAL_MAX_BYTES} bytes"
            ))));
        }
        if serde_json::from_str::<serde_json::Value>(&data).is_err() {
            return Ok(Err(types::Error::Invalid("data is not JSON".to_owned())));
        }
        self.effects_bytes = self.effects_bytes.saturating_add(added);
        self.effects.push(Effect::Emit {
            kind,
            subject,
            data,
        });
        Ok(Ok(()))
    }

    async fn notify(
        &mut self,
        _principal: String,
        _options: types::NotifyOptions,
        _text: String,
        _data: String,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        Ok(Err(types::Error::Unavailable(
            "notifications are not supported by this host yet".to_owned(),
        )))
    }

    async fn contribute_note(
        &mut self,
        _change_id: String,
        _section: String,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        Ok(Err(types::Error::Unavailable(
            "why-notes are not supported by this host yet".to_owned(),
        )))
    }

    async fn set_timer(&mut self, key: String, at_ms: u64) -> wasmtime::Result<()> {
        if self.read_only() {
            wasmtime::bail!("effects.set-timer in a read-only call");
        }
        if key.is_empty() || key.len() > TIMER_KEY_MAX_BYTES {
            wasmtime::bail!("effects.set-timer key must be 1..={TIMER_KEY_MAX_BYTES} bytes");
        }
        if self.effects.len() >= EFFECTS_MAX_COUNT {
            wasmtime::bail!("call exceeded maximum of {EFFECTS_MAX_COUNT} effects");
        }
        if self.effects_bytes.saturating_add(key.len()) > EFFECTS_TOTAL_MAX_BYTES {
            wasmtime::bail!("buffered effects exceed {EFFECTS_TOTAL_MAX_BYTES} bytes");
        }
        self.effects_bytes = self.effects_bytes.saturating_add(key.len());
        self.effects.push(Effect::SetTimer { key, at_ms });
        Ok(())
    }
}

impl calls::Host for HostState {
    async fn call(
        &mut self,
        extension: String,
        repo: Option<String>,
        tool: String,
        args: String,
    ) -> wasmtime::Result<Result<String, types::Error>> {
        if self.kind == CallKind::ReadOnly {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        let Some(caller) = self.caller.clone() else {
            return Ok(Err(types::Error::Denied(
                "calls to other extensions are not available here".to_owned(),
            )));
        };
        match caller.call(&extension, repo.as_deref(), &tool, &args).await {
            Ok(result) => Ok(result),
            Err(error) => Ok(Err(types::Error::Unavailable(format!("{error:#}")))),
        }
    }
}

/// Whether `name` is a full ref under `prefix` that Git accepts, in the conservative subset the
/// forge's own routes take.
fn valid_ref(name: &str, prefix: &str) -> bool {
    name.len() <= GIT_NAME_MAX_BYTES
        && !name.contains("..")
        && name.strip_prefix(prefix).is_some_and(|short| {
            short.split('/').all(|part| {
                !part.is_empty()
                    && !part.starts_with(['.', '-'])
                    && !part.ends_with('.')
                    && !part.ends_with(".lock")
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.+@=,#".contains(&b))
            })
        })
}

fn valid_commit(sha: &str) -> bool {
    sha.len() == 40
        && sha
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && sha.bytes().any(|b| b != b'0')
}

/// Whether `name` is a ref that `git.fetch` writes: `refs/pulls/<name>/head`.
fn valid_fetched_ref(name: &str) -> bool {
    valid_ref(name, "refs/pulls/")
        && name
            .strip_prefix("refs/pulls/")
            .and_then(|rest| rest.strip_suffix("/head"))
            .is_some_and(|pull| !pull.is_empty() && !pull.contains('/'))
}

fn check_job(job: &str) -> Result<(), String> {
    if job.is_empty() || job.len() > GIT_NAME_MAX_BYTES {
        return Err(format!("job must be 1..={GIT_NAME_MAX_BYTES} bytes"));
    }
    Ok(())
}

/// What is wrong with a start, before anything runs. Whether there is such a pipeline is known
/// when it starts.
fn check_start(request: &BuildStart) -> Result<(), String> {
    check_job(&request.job)?;
    for name in [&request.project, &request.pipeline] {
        if name.is_empty() || name.len() > GIT_NAME_MAX_BYTES {
            return Err(format!("{name:?} names no project or pipeline"));
        }
    }
    if request.inputs_bytes() > BUILD_INPUTS_MAX_BYTES {
        return Err("the inputs are too large".to_owned());
    }
    Ok(())
}

/// What is wrong with a branch update, before anything runs.
fn check_update(request: &git::UpdateRequest) -> Result<(), String> {
    check_job(&request.job)?;
    let fetched = valid_fetched_ref(&request.source);
    if !valid_ref(&request.target, "refs/heads/") {
        return Err(format!("{:?} is not a full branch ref", request.target));
    }
    if !fetched && !valid_ref(&request.source, "refs/heads/") {
        return Err(format!("{:?} is not a full branch ref", request.source));
    }
    if fetched && request.delete_source {
        return Err("a fetched ref is not deleted".to_owned());
    }
    if request.target == request.source {
        return Err("target and source are the same branch".to_owned());
    }
    for sha in [&request.expected_target, &request.expected_source] {
        if !valid_commit(sha) {
            return Err(format!("{sha:?} is not a full commit id"));
        }
    }
    let message = request.message.as_deref().unwrap_or_default();
    if message.len() > GIT_MESSAGE_MAX_BYTES || message.contains('\0') {
        return Err(format!(
            "message must be at most {GIT_MESSAGE_MAX_BYTES} bytes without NUL"
        ));
    }
    if request.strategy == git::Strategy::Squash && message.trim().is_empty() {
        return Err("a squash needs a message".to_owned());
    }
    Ok(())
}

/// What is wrong with a tag, before anything runs.
fn check_tag(request: &git::TagRequest) -> Result<(), String> {
    check_job(&request.job)?;
    if !valid_ref(&request.name, "refs/tags/") {
        return Err(format!("{:?} is not a full tag ref", request.name));
    }
    if !valid_commit(&request.commit) {
        return Err(format!("{:?} is not a full commit id", request.commit));
    }
    if let Some(message) = &request.message
        && (message.len() > GIT_MESSAGE_MAX_BYTES
            || message.contains('\0')
            || message.trim().is_empty())
    {
        return Err(format!(
            "message must be 1..={GIT_MESSAGE_MAX_BYTES} bytes without NUL"
        ));
    }
    Ok(())
}

/// Whether `name` can name a deploy key.
fn valid_key_name(name: &str) -> bool {
    name.len() <= DEPLOY_KEY_NAME_MAX_BYTES
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// What is wrong with a push, before anything runs. The host's egress check covers the URL.
fn check_push(request: &git::PushRequest) -> Result<(), String> {
    if request.job.is_empty() || request.job.len() > GIT_NAME_MAX_BYTES {
        return Err(format!("job must be 1..={GIT_NAME_MAX_BYTES} bytes"));
    }
    if !valid_key_name(&request.deploy_key) {
        return Err(format!("{:?} is not a deploy key name", request.deploy_key));
    }
    if let Some(key) = &request.host_key
        && !valid_host_key(key)
    {
        return Err("host-key is not a public host key such as \"ssh-ed25519 AAAA…\"".to_owned());
    }
    if request.branches.is_empty() || request.branches.len() > GIT_PUSH_MAX_BRANCHES {
        return Err(format!("branches must name 1..={GIT_PUSH_MAX_BRANCHES}"));
    }
    for branch in &request.branches {
        let name = branch.strip_suffix('*').unwrap_or(branch);
        if branch.is_empty()
            || branch.len() > GIT_NAME_MAX_BYTES
            || name.contains(|c: char| c == '*' || c == ':' || c.is_whitespace() || c.is_control())
        {
            return Err(format!("{branch:?} does not name branches"));
        }
    }
    for lease in &request.leases {
        let mirrored = ["refs/heads/", "refs/tags/"]
            .iter()
            .any(|prefix| lease.ref_name.starts_with(prefix));
        // `:` separates the ref from its commit in the lease Git is given.
        if !mirrored || lease.ref_name.contains([':', '\0', '\n']) || !valid_commit(&lease.commit) {
            return Err(format!("the lease on {:?} is not valid", lease.ref_name));
        }
    }
    Ok(())
}

/// What is wrong with a fetch, before anything runs. Whether the address may be reached is the
/// host's to say when it fetches.
fn check_fetch(request: &git::FetchRequest) -> Result<(), String> {
    check_job(&request.job)?;
    if request.url.len() > GIT_URL_MAX_BYTES || !request.url.starts_with("https://") {
        return Err(format!(
            "url must be an https address of at most {GIT_URL_MAX_BYTES} bytes"
        ));
    }
    for name in [&request.branch, &request.onto] {
        if !valid_ref(name, "refs/heads/") {
            return Err(format!("{name:?} is not a full branch ref"));
        }
    }
    if !valid_fetched_ref(&request.target) {
        return Err(format!(
            "{:?} is not refs/pulls/<name>/head",
            request.target
        ));
    }
    Ok(())
}

/// Whether `key` is an algorithm and a base64 public key, as in a `known_hosts` line.
fn valid_host_key(key: &str) -> bool {
    key.len() <= GIT_HOST_KEY_MAX_BYTES
        && key.split_once(' ').is_some_and(|(algorithm, data)| {
            matches!(
                algorithm,
                "ssh-ed25519"
                    | "ssh-rsa"
                    | "ecdsa-sha2-nistp256"
                    | "ecdsa-sha2-nistp384"
                    | "ecdsa-sha2-nistp521"
            ) && data.starts_with("AAAA")
                && data
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
        })
}

/// What is wrong with an approval, before anything runs.
fn check_approval(request: &git::ApproveRequest) -> Result<(), String> {
    check_job(&request.job)?;
    if !valid_fetched_ref(&request.source) {
        return Err(format!(
            "{:?} is not refs/pulls/<name>/head",
            request.source
        ));
    }
    if !valid_commit(&request.commit) {
        return Err(format!("{:?} is not a full commit id", request.commit));
    }
    Ok(())
}

/// What is wrong with a query for commits, before anything runs.
fn check_commit_query(query: &git::CommitQuery) -> Result<(), String> {
    for sha in query.since.iter().chain([&query.until]) {
        if !valid_commit(sha) {
            return Err(format!("{sha:?} is not a full commit id"));
        }
    }
    if let Some(path) = &query.path
        && (path.len() > GIT_NAME_MAX_BYTES
            || path.contains('\0')
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == ".."))
    {
        return Err(format!("{path:?} is not a path in the repository"));
    }
    if query.limit == 0 || query.limit > GIT_COMMITS_MAX {
        return Err(format!("limit must be 1..={GIT_COMMITS_MAX}"));
    }
    Ok(())
}

impl HostState {
    /// Buffers a Git effect of about `size` bytes.
    fn push_git(&mut self, effect: Effect, size: usize) -> Result<(), types::Error> {
        if self.effects.len() >= EFFECTS_MAX_COUNT {
            return Err(types::Error::Invalid(format!(
                "call exceeded maximum of {EFFECTS_MAX_COUNT} effects"
            )));
        }
        if self.effects_bytes.saturating_add(size) > EFFECTS_TOTAL_MAX_BYTES {
            return Err(types::Error::Invalid(format!(
                "buffered effects exceed {EFFECTS_TOTAL_MAX_BYTES} bytes"
            )));
        }
        self.effects_bytes += size;
        self.effects.push(effect);
        Ok(())
    }
}

impl statements::Host for HostState {
    async fn verify(
        &mut self,
        namespace: String,
        payload: Vec<u8>,
        signatures: Vec<String>,
    ) -> wasmtime::Result<Result<Vec<statements::Signer>, types::Error>> {
        // One bounded batch per invocation. A loop inside a guest cannot start
        // unbounded outbound work or stall all other users of this installation.
        let Some(verifier) = self
            .statements
            .take()
            .filter(|_| self.kind == CallKind::ReadWrite)
        else {
            return Ok(Err(types::Error::Denied("statements.verify".into())));
        };
        if payload.is_empty()
            || payload.len() > 128 * 1024
            || !(1..=8).contains(&signatures.len())
            || signatures.iter().any(|s| s.len() > 1024)
        {
            return Ok(Err(types::Error::Invalid(
                "expected 1–8 signatures on at most 128 KiB".into(),
            )));
        }
        Ok(verifier.verify(&namespace, &payload, &signatures).await)
    }
}

impl builds::Host for HostState {
    async fn pipelines(&mut self) -> wasmtime::Result<Result<Vec<builds::Pipeline>, types::Error>> {
        let Some(access) = self.builds.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(access
            .pipelines()
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn inputs(
        &mut self,
    ) -> wasmtime::Result<Result<Vec<builds::PipelineInputs>, types::Error>> {
        let Some(access) = self.builds.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(access
            .inputs()
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn start(
        &mut self,
        request: builds::StartRequest,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        let start = BuildStart::from(request);
        Ok(self
            .check_build(&start)
            .and_then(|()| self.start_build(start)))
    }

    async fn start_with(
        &mut self,
        request: builds::StartRequest,
        inputs: Vec<(String, String)>,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        let start = BuildStart {
            inputs,
            ..BuildStart::from(request)
        };
        if let Err(refused) = self.check_build(&start) {
            return Ok(Err(refused));
        }
        // Again in the CI ledger, which decides. Here the person learns of it at once.
        if let Some(access) = self.builds.clone() {
            match access.inputs_refusal(&start).await {
                Ok(None) => {}
                Ok(Some(problem)) => return Ok(Err(types::Error::Invalid(problem))),
                Err(error) => {
                    return Ok(Err(types::Error::Unavailable(format!("{error:#}"))));
                }
            }
        }
        Ok(self.start_build(start))
    }
}

impl HostState {
    /// Whether this call may start pipelines, and `start` names one.
    fn check_build(&self, start: &BuildStart) -> Result<(), types::Error> {
        if self.read_only() {
            return Err(types::Error::Denied("read-only".to_owned()));
        }
        let refusal = match &self.builds {
            Some(access) => access.start_refusal(&start.project),
            None => Some("grant".to_owned()),
        };
        if let Some(reason) = refusal {
            return Err(types::Error::Denied(reason));
        }
        check_start(start).map_err(types::Error::Invalid)
    }

    fn start_build(&mut self, start: BuildStart) -> Result<(), types::Error> {
        let size = 3 * GIT_NAME_MAX_BYTES + start.inputs_bytes();
        self.push_git(Effect::BuildStart(start), size)
    }
}

impl HostState {
    async fn compared_paths(
        &mut self,
        base: &str,
        commit: &str,
        against: Against,
    ) -> wasmtime::Result<Result<git::PathList, types::Error>> {
        for sha in [base, commit] {
            if !valid_commit(sha) {
                return Ok(Err(types::Error::Invalid(format!(
                    "{sha:?} is not a full commit id"
                ))));
            }
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(match git.changed_paths(base, commit, against).await {
            Ok(Some(paths)) => Ok(paths),
            Ok(None) => {
                self.missing_commits = true;
                Err(types::Error::NotFound(
                    "the repository lacks one of these commits".to_owned(),
                ))
            }
            Err(error) => Err(types::Error::Unavailable(format!("{error:#}"))),
        })
    }
}

impl git::Host for HostState {
    async fn opening_client(
        &mut self,
        commit: String,
        number: u32,
    ) -> wasmtime::Result<Result<Option<String>, types::Error>> {
        if !valid_commit(&commit) || number == 0 {
            return Ok(Err(types::Error::Invalid("invalid opening".into())));
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".into())));
        };
        Ok(git
            .opening_client(&commit, number)
            .await
            .map_err(|_| types::Error::Unavailable("notes unavailable".into())))
    }

    async fn resolve(
        &mut self,
        ref_name: String,
    ) -> wasmtime::Result<Result<Option<String>, types::Error>> {
        if !valid_ref(&ref_name, "refs/heads/") && !valid_ref(&ref_name, "refs/tags/") {
            return Ok(Err(types::Error::Invalid(format!(
                "{ref_name:?} is not a full branch or tag ref"
            ))));
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(git
            .resolve(&ref_name)
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn is_ancestor(
        &mut self,
        ancestor: String,
        commit: String,
    ) -> wasmtime::Result<Result<bool, types::Error>> {
        for sha in [&ancestor, &commit] {
            if !valid_commit(sha) {
                return Ok(Err(types::Error::Invalid(format!(
                    "{sha:?} is not a full commit id"
                ))));
            }
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(git
            .is_ancestor(&ancestor, &commit)
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn update(
        &mut self,
        request: git::UpdateRequest,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        let refusal = match &self.git {
            Some(git) => git.update_refusal(),
            None => Some("grant".to_owned()),
        };
        if let Some(reason) = refusal {
            return Ok(Err(types::Error::Denied(reason)));
        }
        if let Err(problem) = check_update(&request) {
            return Ok(Err(types::Error::Invalid(problem)));
        }
        let size = request.message.as_ref().map_or(0, String::len) + 4 * GIT_NAME_MAX_BYTES;
        Ok(self.push_git(Effect::GitUpdate(request), size))
    }

    async fn create_tag(
        &mut self,
        request: git::TagRequest,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        let refusal = match &self.git {
            Some(git) => git.tag_refusal(),
            None => Some("grant".to_owned()),
        };
        if let Some(reason) = refusal {
            return Ok(Err(types::Error::Denied(reason)));
        }
        if let Err(problem) = check_tag(&request) {
            return Ok(Err(types::Error::Invalid(problem)));
        }
        let size = request.message.as_ref().map_or(0, String::len) + 2 * GIT_NAME_MAX_BYTES;
        Ok(self.push_git(Effect::GitTag(request), size))
    }

    async fn fetch(
        &mut self,
        request: git::FetchRequest,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        let refusal = match &self.git {
            Some(git) => git.fetch_refusal(),
            None => Some("grant".to_owned()),
        };
        if let Some(reason) = refusal {
            return Ok(Err(types::Error::Denied(reason)));
        }
        if let Err(problem) = check_fetch(&request) {
            return Ok(Err(types::Error::Invalid(problem)));
        }
        let size = request.url.len() + 4 * GIT_NAME_MAX_BYTES;
        Ok(self.push_git(Effect::GitFetch(request), size))
    }

    async fn approve(
        &mut self,
        request: git::ApproveRequest,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        let refusal = match &self.git {
            Some(git) => git.approve_refusal(),
            None => Some("grant".to_owned()),
        };
        if let Some(reason) = refusal {
            return Ok(Err(types::Error::Denied(reason)));
        }
        if let Err(problem) = check_approval(&request) {
            return Ok(Err(types::Error::Invalid(problem)));
        }
        Ok(self.push_git(Effect::GitApprove(request), 2 * GIT_NAME_MAX_BYTES))
    }

    async fn commits(
        &mut self,
        query: git::CommitQuery,
    ) -> wasmtime::Result<Result<git::CommitList, types::Error>> {
        if let Err(problem) = check_commit_query(&query) {
            return Ok(Err(types::Error::Invalid(problem)));
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(git
            .commits(&query)
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn changed_paths(
        &mut self,
        base: String,
        commit: String,
    ) -> wasmtime::Result<Result<git::PathList, types::Error>> {
        self.compared_paths(&base, &commit, Against::Shared).await
    }

    async fn differing_paths(
        &mut self,
        base: String,
        commit: String,
    ) -> wasmtime::Result<Result<git::PathList, types::Error>> {
        self.compared_paths(&base, &commit, Against::Base).await
    }

    async fn deploy_key(
        &mut self,
        name: String,
    ) -> wasmtime::Result<Result<Option<String>, types::Error>> {
        if !valid_key_name(&name) {
            return Ok(Err(types::Error::Invalid(format!(
                "{name:?} is not a deploy key name"
            ))));
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        Ok(git
            .deploy_key(&name)
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn make_deploy_key(
        &mut self,
        name: String,
    ) -> wasmtime::Result<Result<String, types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        if !valid_key_name(&name) {
            return Ok(Err(types::Error::Invalid(format!(
                "{name:?} is not a deploy key name"
            ))));
        }
        let Some(git) = self.git.clone() else {
            return Ok(Err(types::Error::Denied("grant".to_owned())));
        };
        if let Some(reason) = git.deploy_key_refusal() {
            return Ok(Err(types::Error::Denied(reason)));
        }
        Ok(git
            .make_deploy_key(&name)
            .await
            .map_err(|error| types::Error::Unavailable(format!("{error:#}"))))
    }

    async fn push(
        &mut self,
        request: git::PushRequest,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        if self.read_only() {
            return Ok(Err(types::Error::Denied("read-only".to_owned())));
        }
        if let Err(problem) = check_push(&request) {
            return Ok(Err(types::Error::Invalid(problem)));
        }
        let refusal = match &self.git {
            Some(git) => git.push_refusal(&request.url),
            None => Some("grant".to_owned()),
        };
        if let Some(reason) = refusal {
            return Ok(Err(types::Error::Denied(reason)));
        }
        let leases: usize = request
            .leases
            .iter()
            .map(|lease| lease.ref_name.len() + lease.commit.len())
            .sum();
        let branches: usize = request.branches.iter().map(String::len).sum();
        let size = leases + branches + request.url.len() + 2 * GIT_NAME_MAX_BYTES;
        Ok(self.push_git(Effect::GitPush(request), size))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use anyhow::Result;
    use async_trait::async_trait;
    use wasmtime::StoreLimitsBuilder;

    use super::{
        CallKind, EFFECT_DATA_MAX_BYTES, EFFECTS_MAX_COUNT, HostState, KV_KEY_MAX_BYTES,
        KV_VALUE_MAX_BYTES, SQL_MAX_ROWS, TIMER_KEY_MAX_BYTES,
    };
    use crate::bindings::{
        effects::Host as _, git, git::Host as _, host, host::Host as _, kv::Host as _,
        sql::Host as _, types,
    };
    use crate::{Against, GitAccess, SqlBackend, SqlRows, SqlValue};

    /// An in-memory database whose read-only statements run with `query_only`, as the actor's do.
    struct Memory {
        conn: Mutex<rusqlite::Connection>,
        write_calls: AtomicUsize,
    }

    impl Memory {
        fn new(conn: rusqlite::Connection) -> Arc<Self> {
            Arc::new(Self {
                conn: Mutex::new(conn),
                write_calls: AtomicUsize::new(0),
            })
        }

        fn count(&self) -> i64 {
            let connection = self.conn.lock().expect("never poisoned");
            connection
                .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
                .expect("count rows")
        }

        fn exec_inner(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
            let connection = self.conn.lock().expect("never poisoned");
            let mut statement = connection.prepare(query)?;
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
            let width = statement.column_count();
            let mut rows = statement.query(rusqlite::params_from_iter(params))?;
            let mut values = Vec::new();
            while let Some(row) = rows.next()? {
                let mut out = Vec::with_capacity(width);
                for index in 0..width {
                    out.push(match row.get_ref(index)? {
                        rusqlite::types::ValueRef::Null => SqlValue::Null,
                        rusqlite::types::ValueRef::Integer(v) => SqlValue::Integer(v),
                        rusqlite::types::ValueRef::Real(v) => SqlValue::Real(v),
                        rusqlite::types::ValueRef::Text(v) => {
                            SqlValue::Text(String::from_utf8_lossy(v).into_owned())
                        }
                        rusqlite::types::ValueRef::Blob(v) => SqlValue::Blob(v.to_vec()),
                    });
                }
                values.push(out);
            }
            drop(rows);
            let rows_written = if width == 0 { connection.changes() } else { 0 };
            Ok(SqlRows {
                columns: Vec::new(),
                values,
                rows_written,
            })
        }
    }

    #[async_trait]
    impl SqlBackend for Memory {
        async fn exec(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
            self.write_calls.fetch_add(1, Ordering::Relaxed);
            self.exec_inner(query, params)
        }

        async fn exec_read_only(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows> {
            let set = |on: bool| {
                self.conn
                    .lock()
                    .expect("never poisoned")
                    .pragma_update(None, "query_only", on)
            };
            set(true)?;
            let result = self.exec_inner(query, params);
            let reset = set(false);
            result.and_then(|rows| reset.map(|_| rows).map_err(anyhow::Error::from))
        }

        async fn exec_script(&self, script: &str) -> Result<()> {
            self.conn
                .lock()
                .expect("never poisoned")
                .execute_batch(script)?;
            Ok(())
        }
    }

    fn state(memory: &Arc<Memory>, kind: CallKind) -> HostState {
        let sql: Arc<dyn SqlBackend> = memory.clone();
        HostState::new(
            sql,
            String::new(),
            kind,
            StoreLimitsBuilder::new().build(),
            "test".to_owned(),
            None,
            None,
        )
    }

    struct Refs(Option<String>);

    #[async_trait]
    impl GitAccess for Refs {
        async fn resolve(&self, ref_name: &str) -> Result<Option<String>> {
            Ok((ref_name == "refs/heads/main").then(|| "a".repeat(40)))
        }

        async fn is_ancestor(&self, ancestor: &str, commit: &str) -> Result<bool> {
            Ok(ancestor == commit)
        }

        async fn commits(&self, query: &git::CommitQuery) -> Result<git::CommitList> {
            Ok(git::CommitList {
                commits: Vec::new(),
                truncated: query.path.is_some(),
            })
        }

        async fn changed_paths(
            &self,
            base: &str,
            commit: &str,
            _against: Against,
        ) -> Result<Option<git::PathList>> {
            Ok((base != commit).then(|| git::PathList {
                paths: vec!["README.md".to_owned()],
                truncated: false,
            }))
        }

        fn update_refusal(&self) -> Option<String> {
            self.0.clone()
        }

        fn tag_refusal(&self) -> Option<String> {
            self.0.clone()
        }

        fn push_refusal(&self, url: &str) -> Option<String> {
            (!url.contains("@github.com:")).then(|| "egress_denied".to_owned())
        }

        async fn deploy_key(&self, name: &str) -> Result<Option<String>> {
            Ok((name == "github").then(|| "ssh-ed25519 AAAA".to_owned()))
        }

        fn deploy_key_refusal(&self) -> Option<String> {
            self.0.clone()
        }

        async fn make_deploy_key(&self, name: &str) -> Result<String> {
            Ok(format!("ssh-ed25519 {name}"))
        }

        fn fetch_refusal(&self) -> Option<String> {
            self.0.clone()
        }

        fn approve_refusal(&self) -> Option<String> {
            self.0.clone()
        }
    }

    fn rebase() -> git::UpdateRequest {
        git::UpdateRequest {
            job: "1".to_owned(),
            target: "refs/heads/main".to_owned(),
            expected_target: "a".repeat(40),
            source: "refs/heads/feature/a-1".to_owned(),
            expected_source: "b".repeat(40),
            strategy: git::Strategy::Rebase,
            message: None,
            delete_source: false,
        }
    }

    fn push() -> git::PushRequest {
        git::PushRequest {
            job: "1".to_owned(),
            deploy_key: "github".to_owned(),
            url: "git@github.com:acme/web.git".to_owned(),
            host_key: None,
            mode: git::PushMode::ForceWithLease,
            branches: vec!["main".to_owned(), "release/*".to_owned()],
            leases: vec![git::Lease {
                ref_name: "refs/heads/main".to_owned(),
                commit: "a".repeat(40),
            }],
        }
    }

    #[tokio::test]
    async fn pushes_are_buffered_only_when_allowed_and_well_formed() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open"));
        let mut call = state(&memory, CallKind::ReadWrite);
        let refused = call.push(push()).await.expect("no trap");
        assert!(
            matches!(refused, Err(types::Error::Denied(reason)) if reason == "grant"),
            "no git access"
        );
        call.git = Some(Arc::new(Refs(None)));
        assert!(call.push(push()).await.expect("no trap").is_ok());
        assert!(matches!(
            call.effects.as_slice(),
            [super::Effect::GitPush(_)]
        ));
        let elsewhere = git::PushRequest {
            url: "git@example.com:acme/web.git".to_owned(),
            ..push()
        };
        let refused = call.push(elsewhere).await.expect("no trap");
        assert!(matches!(refused, Err(types::Error::Denied(reason)) if reason == "egress_denied"));
        for wrong in [
            git::PushRequest {
                deploy_key: "../other".to_owned(),
                ..push()
            },
            git::PushRequest {
                branches: Vec::new(),
                ..push()
            },
            git::PushRequest {
                branches: vec!["re*/x".to_owned()],
                ..push()
            },
            git::PushRequest {
                host_key: Some("ssh-ed25519 AAAA\nevil ssh-ed25519 AAAA".to_owned()),
                ..push()
            },
            git::PushRequest {
                leases: vec![git::Lease {
                    ref_name: "refs/heads/main:x".to_owned(),
                    commit: "a".repeat(40),
                }],
                ..push()
            },
        ] {
            let refused = call.push(wrong).await.expect("no trap");
            assert!(matches!(refused, Err(types::Error::Invalid(_))));
        }
        let mut reading = state(&memory, CallKind::ReadTool);
        reading.git = Some(Arc::new(Refs(None)));
        assert!(matches!(
            reading.push(push()).await.expect("no trap"),
            Err(types::Error::Denied(_))
        ));
    }

    #[tokio::test]
    async fn deploy_keys_are_read_freely_and_made_only_when_allowed() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open"));
        let mut call = state(&memory, CallKind::ReadWrite);
        call.git = Some(Arc::new(Refs(Some("admin".to_owned()))));
        let read = call.deploy_key("github".to_owned()).await.expect("no trap");
        assert!(matches!(read, Ok(Some(_))));
        let refused = call
            .make_deploy_key("github".to_owned())
            .await
            .expect("no trap");
        assert!(matches!(refused, Err(types::Error::Denied(reason)) if reason == "admin"));
        call.git = Some(Arc::new(Refs(None)));
        for (name, valid) in [("github", true), ("GitHub", false), ("a/b", false)] {
            let made = call
                .make_deploy_key(name.to_owned())
                .await
                .expect("no trap");
            assert_eq!(made.is_ok(), valid, "{name}");
        }
    }

    #[tokio::test]
    async fn branch_updates_are_buffered_only_when_allowed_and_well_formed() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open SQLite"));
        let mut host = state(&memory, CallKind::ReadWrite);
        let refused = |answer: wasmtime::Result<Result<(), types::Error>>, reason: &str| {
            assert!(
                matches!(answer, Ok(Err(types::Error::Denied(ref why))) if why == reason),
                "{answer:?}"
            );
        };
        refused(host.update(rebase()).await, "grant");
        host.git = Some(Arc::new(Refs(Some("write".to_owned()))));
        refused(host.update(rebase()).await, "write");
        let mut reader = state(&memory, CallKind::ReadTool);
        reader.git = Some(Arc::new(Refs(None)));
        refused(reader.update(rebase()).await, "read-only");

        host.git = Some(Arc::new(Refs(None)));
        let broken: [fn(&mut git::UpdateRequest); 7] = [
            |r| r.job.clear(),
            |r| r.target = "main".to_owned(),
            |r| r.target = "refs/tags/v1".to_owned(),
            |r| r.source = "refs/heads/--upload-pack".to_owned(),
            |r| r.source.clone_from(&r.target),
            |r| r.expected_target = "HEAD".to_owned(),
            |r| r.strategy = git::Strategy::Squash,
        ];
        for (index, change) in broken.iter().enumerate() {
            let mut request = rebase();
            change(&mut request);
            let answer = host.update(request).await.expect("no trap");
            assert!(
                matches!(answer, Err(types::Error::Invalid(_))),
                "request {index} was {answer:?}"
            );
        }
        assert!(host.effects.is_empty());
        host.update(rebase())
            .await
            .expect("no trap")
            .expect("allowed");
        assert!(matches!(host.effects[..], [super::Effect::GitUpdate(_)]));
    }

    #[tokio::test]
    async fn tags_are_buffered_only_when_allowed_and_well_formed() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open SQLite"));
        let tag = || git::TagRequest {
            job: "1".to_owned(),
            name: "refs/tags/web/v1.0.0".to_owned(),
            commit: "a".repeat(40),
            message: Some("web 1.0.0".to_owned()),
        };
        let mut host = state(&memory, CallKind::ReadWrite);
        for (git, reason) in [(None, "grant"), (Some("write"), "write")] {
            host.git =
                git.map(|why| Arc::new(Refs(Some(str::to_owned(why)))) as Arc<dyn GitAccess>);
            let answer = host.create_tag(tag()).await.expect("no trap");
            assert!(matches!(answer, Err(types::Error::Denied(ref why)) if why == reason));
        }
        let mut reader = state(&memory, CallKind::ReadTool);
        reader.git = Some(Arc::new(Refs(None)));
        let answer = reader.create_tag(tag()).await.expect("no trap");
        assert!(matches!(answer, Err(types::Error::Denied(ref why)) if why == "read-only"));

        host.git = Some(Arc::new(Refs(None)));
        let broken: [fn(&mut git::TagRequest); 5] = [
            |r| r.job.clear(),
            |r| r.name = "refs/heads/main".to_owned(),
            |r| r.name = "refs/tags/v1 0".to_owned(),
            |r| r.commit = "HEAD".to_owned(),
            |r| r.message = Some(" ".to_owned()),
        ];
        for (index, change) in broken.iter().enumerate() {
            let mut request = tag();
            change(&mut request);
            let answer = host.create_tag(request).await.expect("no trap");
            assert!(
                matches!(answer, Err(types::Error::Invalid(_))),
                "request {index} was {answer:?}"
            );
        }
        assert!(host.effects.is_empty());
        host.create_tag(tag())
            .await
            .expect("no trap")
            .expect("allowed");
        assert!(matches!(host.effects[..], [super::Effect::GitTag(_)]));
    }

    #[tokio::test]
    async fn fetches_and_approvals_name_only_the_refs_they_may() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open SQLite"));
        let fetch = || git::FetchRequest {
            job: "1".to_owned(),
            url: "https://example.com/ada/api".to_owned(),
            branch: "refs/heads/topic".to_owned(),
            target: "refs/pulls/7/head".to_owned(),
            onto: "refs/heads/main".to_owned(),
        };
        let approval = || git::ApproveRequest {
            job: "2".to_owned(),
            source: "refs/pulls/7/head".to_owned(),
            commit: "a".repeat(40),
        };
        let mut host = state(&memory, CallKind::ReadWrite);
        for (git, reason) in [(None, "grant"), (Some("write"), "write")] {
            host.git =
                git.map(|why| Arc::new(Refs(Some(str::to_owned(why)))) as Arc<dyn GitAccess>);
            let answer = host.fetch(fetch()).await.expect("no trap");
            assert!(matches!(answer, Err(types::Error::Denied(ref why)) if why == reason));
            let answer = host.approve(approval()).await.expect("no trap");
            assert!(matches!(answer, Err(types::Error::Denied(ref why)) if why == reason));
        }
        host.git = Some(Arc::new(Refs(None)));
        let broken: [fn(&mut git::FetchRequest); 7] = [
            |r| r.job.clear(),
            |r| r.url = "http://example.com/ada/api".to_owned(),
            |r| r.url = "ext::sh -c id".to_owned(),
            |r| r.branch = "--upload-pack=id".to_owned(),
            |r| r.target = "refs/heads/main".to_owned(),
            |r| r.target = "refs/pulls/7/checks".to_owned(),
            |r| r.target = "refs/pulls/7/x/head".to_owned(),
        ];
        for (index, change) in broken.iter().enumerate() {
            let mut request = fetch();
            change(&mut request);
            let answer = host.fetch(request).await.expect("no trap");
            assert!(
                matches!(answer, Err(types::Error::Invalid(_))),
                "request {index} was {answer:?}"
            );
        }
        let mut branch = approval();
        branch.source = "refs/heads/main".to_owned();
        let answer = host.approve(branch).await.expect("no trap");
        assert!(matches!(answer, Err(types::Error::Invalid(_))));

        // A fetched ref lands like a branch, but is never deleted.
        let mut landing = rebase();
        landing.source = "refs/pulls/7/head".to_owned();
        landing.delete_source = true;
        let answer = host.update(landing.clone()).await.expect("no trap");
        assert!(matches!(answer, Err(types::Error::Invalid(_))));
        assert!(host.effects.is_empty());
        landing.delete_source = false;
        host.update(landing)
            .await
            .expect("no trap")
            .expect("allowed");
        host.fetch(fetch())
            .await
            .expect("no trap")
            .expect("allowed");
        host.approve(approval())
            .await
            .expect("no trap")
            .expect("allowed");
        assert!(matches!(
            host.effects[..],
            [
                super::Effect::GitUpdate(_),
                super::Effect::GitFetch(_),
                super::Effect::GitApprove(_)
            ]
        ));
    }

    #[tokio::test]
    async fn commit_queries_are_checked() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open SQLite"));
        let mut host = state(&memory, CallKind::ReadTool);
        let query = || git::CommitQuery {
            since: None,
            until: "a".repeat(40),
            path: Some("projects/web".to_owned()),
            limit: 10,
        };
        let answer = host.commits(query()).await.expect("no trap");
        assert!(matches!(answer, Err(types::Error::Denied(_))));
        host.git = Some(Arc::new(Refs(None)));
        assert!(host.commits(query()).await.expect("no trap").is_ok());
        let broken: [fn(&mut git::CommitQuery); 5] = [
            |q| q.since = Some("main".to_owned()),
            |q| q.until.clear(),
            |q| q.path = Some("../x".to_owned()),
            |q| q.path = Some("/x".to_owned()),
            |q| q.limit = 501,
        ];
        for (index, change) in broken.iter().enumerate() {
            let mut query = query();
            change(&mut query);
            let answer = host.commits(query).await.expect("no trap");
            assert!(
                matches!(answer, Err(types::Error::Invalid(_))),
                "query {index} was {answer:?}"
            );
        }
    }

    #[tokio::test]
    async fn refs_resolve_by_full_name_only() {
        let memory = Memory::new(rusqlite::Connection::open_in_memory().expect("open SQLite"));
        let mut host = state(&memory, CallKind::ReadTool);
        host.git = Some(Arc::new(Refs(None)));
        for name in ["main", "refs/heads/../x", "refs/notes/x", "refs/heads/"] {
            let answer = host.resolve(name.to_owned()).await.expect("no trap");
            assert!(matches!(answer, Err(types::Error::Invalid(_))), "{name}");
        }
        let main = host.resolve("refs/heads/main".to_owned()).await;
        assert_eq!(
            main.expect("no trap").expect("allowed"),
            Some("a".repeat(40))
        );
        let gone = host.resolve("refs/heads/gone".to_owned()).await;
        assert_eq!(gone.expect("no trap").expect("allowed"), None);
    }

    #[tokio::test]
    async fn read_only_calls_cannot_write_behind_a_with_clause() {
        let connection = rusqlite::Connection::open_in_memory().expect("open SQLite");
        connection
            .execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
            .expect("seed");
        let memory = Memory::new(connection);
        for kind in [CallKind::ReadOnly, CallKind::ReadTool] {
            let mut host = state(&memory, kind);
            for query in [
                "WITH a AS (SELECT 1) DELETE FROM t",
                "WITH a AS (SELECT 1) UPDATE t SET x = 9",
                "WITH a AS (SELECT 1) INSERT INTO t SELECT * FROM a",
            ] {
                let answer = host
                    .exec(query.to_owned(), Vec::new())
                    .await
                    .expect("no trap");
                assert!(
                    matches!(answer, Err(types::Error::Invalid(_))),
                    "{kind:?} ran {query}"
                );
            }
            let answer = host
                .exec("SELECT x FROM t".to_owned(), Vec::new())
                .await
                .expect("no trap");
            assert!(answer.is_ok(), "{kind:?} could not read");
        }
        assert_eq!(memory.count(), 1);
        let mut host = state(&memory, CallKind::ReadWrite);
        let answer = host
            .exec("WITH a AS (SELECT 1) DELETE FROM t".to_owned(), Vec::new())
            .await
            .expect("no trap");
        assert!(answer.is_ok());
        assert_eq!(memory.count(), 0);
    }

    #[tokio::test]
    async fn read_only_kv_does_not_create_table_or_call_exec() {
        let connection = rusqlite::Connection::open_in_memory().expect("open SQLite");
        let memory = Memory::new(connection);
        for kind in [CallKind::ReadOnly, CallKind::ReadTool] {
            let mut host = state(&memory, kind);
            assert_eq!(host.get("k".to_owned()).await.expect("get"), None);
            assert!(
                host.list_keys(String::new(), 10)
                    .await
                    .expect("list")
                    .is_empty()
            );
        }
        assert_eq!(
            memory.write_calls.load(Ordering::Relaxed),
            0,
            "read-only kv must not run DDL or exec()"
        );
    }

    #[tokio::test]
    async fn caps_kv_effects_logs_and_sql_rows() {
        let connection = rusqlite::Connection::open_in_memory().expect("open SQLite");
        let memory = Memory::new(connection);
        let mut host = state(&memory, CallKind::ReadWrite);

        assert!(
            host.put("k".repeat(KV_KEY_MAX_BYTES + 1), vec![1])
                .await
                .is_err()
        );
        assert!(
            host.put("k".to_owned(), vec![0; KV_VALUE_MAX_BYTES + 1])
                .await
                .is_err()
        );
        host.put("ok".to_owned(), b"val".to_vec())
            .await
            .expect("put ok");
        assert_eq!(
            host.get("ok".to_owned()).await.expect("get"),
            Some(b"val".to_vec())
        );

        // Log truncation succeeds without panicking even on multi-byte UTF-8.
        let huge_log = "é".repeat(5000);
        host.log(host::Level::Info, huge_log).await.expect("log ok");

        // Oversized effect payload rejected.
        let big = format!(r#"{{"x":"{}"}}"#, "a".repeat(EFFECT_DATA_MAX_BYTES));
        let res = host
            .emit("a.b".to_owned(), None, big)
            .await
            .expect("no trap");
        assert!(matches!(res, Err(types::Error::Invalid(_))));

        // Invalid timer key rejected.
        assert!(host.set_timer(String::new(), 10).await.is_err());
        assert!(
            host.set_timer("k".repeat(TIMER_KEY_MAX_BYTES + 1), 10)
                .await
                .is_err()
        );

        // Effect count cap enforced.
        for i in 0..EFFECTS_MAX_COUNT {
            let res = host
                .emit(format!("e.{i}"), None, "{}".to_owned())
                .await
                .expect("no trap");
            assert!(res.is_ok(), "effect {i}");
        }
        let extra = host
            .emit("e.overflow".to_owned(), None, "{}".to_owned())
            .await
            .expect("no trap");
        assert!(matches!(extra, Err(types::Error::Invalid(_))));

        // SQL row cap enforced.
        let too_many = host
            .exec(
                format!(
                    "WITH RECURSIVE cnt(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM cnt WHERE x <= {}) SELECT x FROM cnt",
                    SQL_MAX_ROWS + 5
                ),
                Vec::new(),
            )
            .await
            .expect("no trap");
        assert!(matches!(too_many, Err(types::Error::Invalid(_))));
    }

    #[tokio::test]
    async fn pragma_query_only_recovers_after_errors_and_allows_writes() {
        let connection = rusqlite::Connection::open_in_memory().expect("open SQLite");
        connection
            .execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
            .expect("seed");
        let memory = Memory::new(connection);

        // Trigger both a SQLite syntax/table error and a query_only violation in read-only mode.
        let mut ro = state(&memory, CallKind::ReadOnly);
        let bad_table = ro
            .exec("SELECT * FROM does_not_exist".to_owned(), Vec::new())
            .await
            .expect("no trap");
        assert!(matches!(bad_table, Err(types::Error::Invalid(_))));
        let write_cte = ro
            .exec("WITH a AS (SELECT 1) DELETE FROM t".to_owned(), Vec::new())
            .await
            .expect("no trap");
        assert!(matches!(write_cte, Err(types::Error::Invalid(_))));

        // Connection must not be poisoned read-only: a subsequent read-write insert must succeed.
        let mut rw = state(&memory, CallKind::ReadWrite);
        let inserted = rw
            .exec("INSERT INTO t VALUES (2)".to_owned(), Vec::new())
            .await
            .expect("no trap");
        assert!(
            inserted.is_ok(),
            "subsequent write after RO errors failed: {inserted:?}"
        );
        assert_eq!(memory.count(), 2);
    }
}
