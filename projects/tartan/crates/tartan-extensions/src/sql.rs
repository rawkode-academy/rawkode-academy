use anyhow::Result;
use async_trait::async_trait;

/// One SQLite value.
#[derive(Clone, Debug, PartialEq)]
pub enum SqlValue {
    /// NULL.
    Null,
    /// A 64-bit integer.
    Integer(i64),
    /// A 64-bit float.
    Real(f64),
    /// Text.
    Text(String),
    /// A blob.
    Blob(Vec<u8>),
}

/// The result of one statement.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SqlRows {
    /// The result's column names.
    pub columns: Vec<String>,
    /// The rows, each with one value per column.
    pub values: Vec<Vec<SqlValue>>,
    /// How many rows the statement inserted, updated or deleted.
    pub rows_written: u64,
}

impl SqlRows {
    /// Estimates the in-memory payload size of these rows, in bytes, for host cap enforcement.
    pub fn approx_bytes(&self) -> usize {
        let mut total: usize = self.columns.iter().map(|c| c.len().saturating_add(8)).sum();
        for row in &self.values {
            total = total.saturating_add(8);
            for value in row {
                let size = match value {
                    SqlValue::Null => 8,
                    SqlValue::Integer(_) | SqlValue::Real(_) => 8,
                    SqlValue::Text(s) => s.len().saturating_add(8),
                    SqlValue::Blob(b) => b.len().saturating_add(8),
                };
                total = total.saturating_add(size);
            }
        }
        total
    }
}

/// An installation's SQLite database.
#[async_trait]
pub trait SqlBackend: Send + Sync {
    /// Runs one statement with positional parameters.
    async fn exec(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows>;

    /// Runs one statement that SQLite itself keeps from changing the database, failing when the
    /// statement would write. Read-only calls use this, so a statement that only looks like a
    /// query, such as `WITH a AS (SELECT 1) DELETE FROM t`, is refused by the engine.
    async fn exec_read_only(&self, query: &str, params: Vec<SqlValue>) -> Result<SqlRows>;

    /// Runs a script of statements without parameters, such as a migration.
    async fn exec_script(&self, script: &str) -> Result<()>;
}

/// Calls a tool of another extension's installation for the `calls` import.
#[async_trait]
pub trait ToolCaller: Send + Sync {
    /// Calls `tool` of `extension` (in repository `repo`, for a repository's installation)
    /// with JSON `args`. `Ok(Err(_))` is the callee's or the permission check's refusal; `Err`
    /// is a failure to reach it.
    async fn call(
        &self,
        extension: &str,
        repo: Option<&str>,
        tool: &str,
        args: &str,
    ) -> Result<Result<String, crate::ExtensionError>>;
}

/// Lists and starts the installation repository's pipelines for the `builds` import.
#[async_trait]
pub trait BuildAccess: Send + Sync {
    /// The pipelines the forge runs, sorted by project and name; the project's own for a
    /// project's installation.
    async fn pipelines(&self) -> Result<Vec<crate::BuildPipeline>>;

    /// What people may set when they start one of those, for each that declares something.
    async fn inputs(&self) -> Result<Vec<crate::BuildInputs>>;

    /// Why `start` can't have the inputs it has, or `None` when it can.
    async fn inputs_refusal(&self, start: &crate::BuildStart) -> Result<Option<String>>;

    /// Why this call may not start `project`'s pipelines, or `None` when it may.
    fn start_refusal(&self, project: &str) -> Option<String>;
}

/// What a comparison of two commits starts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Against {
    /// The newest commit both histories hold.
    Shared,
    /// The first commit itself.
    Base,
}

/// Reads and moves the installation repository's refs for the `git` import.
#[async_trait]
pub trait GitAccess: Send + Sync {
    /// Client on a specific pull opening, never the author of the commit.
    async fn opening_client(&self, _commit: &str, _number: u32) -> Result<Option<String>> {
        Ok(None)
    }

    /// The commit `ref_name` (a full branch or tag ref) points to now, or `None`.
    async fn resolve(&self, ref_name: &str) -> Result<Option<String>>;

    /// Whether `ancestor` is `commit` or in its history.
    async fn is_ancestor(&self, ancestor: &str, commit: &str) -> Result<bool>;

    /// The commits `query.until` has and `query.since` lacks, newest first.
    async fn commits(&self, query: &crate::GitCommitQuery) -> Result<crate::GitCommitList>;

    /// The paths `commit` changes against `base`, compared the way `against` says, or `None` when
    /// the repository lacks one of them.
    async fn changed_paths(
        &self,
        base: &str,
        commit: &str,
        against: Against,
    ) -> Result<Option<crate::GitChangedPaths>>;

    /// Why this call may not move a branch, or `None` when it may.
    fn update_refusal(&self) -> Option<String>;

    /// Why this call may not create a tag, or `None` when it may.
    fn tag_refusal(&self) -> Option<String>;

    /// Why this call may not push to `url`, or `None` when it may.
    fn push_refusal(&self, url: &str) -> Option<String>;

    /// The public half of the installation's deploy key `name`, if it has one.
    async fn deploy_key(&self, name: &str) -> Result<Option<String>>;

    /// Why this call may not make a deploy key, or `None` when it may.
    fn deploy_key_refusal(&self) -> Option<String>;

    /// Makes the deploy key `name` unless it exists, and returns its public half.
    async fn make_deploy_key(&self, name: &str) -> Result<String>;

    /// Why this call may not fetch from another repository, or `None` when it may.
    fn fetch_refusal(&self) -> Option<String>;

    /// Why this call may not let CI run for a fetched commit, or `None` when it may.
    fn approve_refusal(&self) -> Option<String>;
}

/// The prefix of every table the host keeps in an installation's database.
pub(crate) const HOST_TABLE_PREFIX: &str = "_tartan_";

/// The prefix of SQLite's internal catalogue tables.
const SQLITE_INTERNAL_PREFIX: &str = "sqlite_";

#[derive(Debug, PartialEq, Eq)]
enum TokenKind {
    Word(String),
    QuotedIdent(String),
    StringLit,
    Semicolon,
    Other,
}

#[derive(Debug)]
struct Token {
    kind: TokenKind,
    start: usize,
    end: usize,
}

/// Tokenizes SQLite SQL, skipping whitespace and `--` / `/* ... */` comments while rejecting
/// NUL bytes and unterminated comments, string literals, or quoted identifiers.
fn tokenize(sql: &str) -> Result<Vec<Token>, &'static str> {
    if sql.contains('\0') {
        return Err("NUL byte in SQL statement");
    }
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment: `-- ... \n`
        if b == b'-' && i + 1 < len && bytes[i + 1] == b'-' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Block comment: `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            let mut closed = false;
            while i + 1 < len {
                if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("unterminated SQL comment");
            }
            continue;
        }
        // Single-quoted string literal: `'...'` with `''` escapes.
        if b == b'\'' {
            let start = i;
            i = scan_quoted(bytes, i, b'\'').ok_or("unterminated SQL string")?;
            tokens.push(Token {
                kind: TokenKind::StringLit,
                start,
                end: i,
            });
            continue;
        }
        // Blob literal: `x'...'` or `X'...'`.
        if matches!(b, b'x' | b'X') && i + 1 < len && bytes[i + 1] == b'\'' {
            let start = i;
            i = scan_quoted(bytes, i + 1, b'\'').ok_or("unterminated SQL blob literal")?;
            tokens.push(Token {
                kind: TokenKind::StringLit,
                start,
                end: i,
            });
            continue;
        }
        // Double-quoted or backtick-quoted identifier.
        if matches!(b, b'"' | b'`') {
            let start = i;
            let (end, ident) = scan_quoted_ident(sql, i, b).ok_or("unterminated SQL identifier")?;
            i = end;
            tokens.push(Token {
                kind: TokenKind::QuotedIdent(ident.to_ascii_lowercase()),
                start,
                end: i,
            });
            continue;
        }
        // Bracket-quoted identifier: `[...]`.
        if b == b'[' {
            let start = i;
            i += 1;
            let inner_start = i;
            while i < len && bytes[i] != b']' {
                i += 1;
            }
            if i >= len {
                return Err("unterminated SQL identifier");
            }
            let ident = sql[inner_start..i].to_ascii_lowercase();
            i += 1;
            tokens.push(Token {
                kind: TokenKind::QuotedIdent(ident),
                start,
                end: i,
            });
            continue;
        }
        if b == b';' {
            tokens.push(Token {
                kind: TokenKind::Semicolon,
                start: i,
                end: i + 1,
            });
            i += 1;
            continue;
        }
        if is_word_start(b) {
            let start = i;
            i += 1;
            while i < len && is_word_continue(bytes[i]) {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Word(sql[start..i].to_ascii_lowercase()),
                start,
                end: i,
            });
            continue;
        }
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Other,
                start,
                end: i,
            });
            continue;
        }
        let start = i;
        i += 1;
        tokens.push(Token {
            kind: TokenKind::Other,
            start,
            end: i,
        });
    }
    Ok(tokens)
}

fn is_word_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_word_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

fn scan_quoted(bytes: &[u8], start: usize, quote: u8) -> Option<usize> {
    let len = bytes.len();
    let mut i = start + 1;
    while i < len {
        if bytes[i] == quote {
            if i + 1 < len && bytes[i + 1] == quote {
                i += 2;
                continue;
            }
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

fn scan_quoted_ident(sql: &str, start: usize, quote: u8) -> Option<(usize, String)> {
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = start + 1;
    let mut out = String::new();
    let mut seg_start = i;
    while i < len {
        if bytes[i] == quote {
            out.push_str(&sql[seg_start..i]);
            if i + 1 < len && bytes[i + 1] == quote {
                out.push(quote as char);
                i += 2;
                seg_start = i;
                continue;
            }
            return Some((i + 1, out));
        }
        i += 1;
    }
    None
}

fn is_forbidden_leading(word: &str) -> bool {
    matches!(
        word,
        "attach"
            | "detach"
            | "pragma"
            | "vacuum"
            | "reindex"
            | "explain"
            | "begin"
            | "commit"
            | "end"
            | "rollback"
            | "savepoint"
            | "release"
    )
}

fn check_forbidden_identifier(ident: &str) -> Option<&'static str> {
    if ident.contains(HOST_TABLE_PREFIX) {
        return Some("the host's tables are not accessible");
    }
    if ident.starts_with(SQLITE_INTERNAL_PREFIX) {
        return Some("SQLite internal tables are not accessible");
    }
    None
}

fn is_create_trigger(tokens: &[Token]) -> bool {
    let word = |idx: usize| match tokens.get(idx).map(|t| &t.kind) {
        Some(TokenKind::Word(w)) => Some(w.as_str()),
        _ => None,
    };
    if word(0) != Some("create") {
        return false;
    }
    match word(1) {
        Some("trigger") => true,
        Some("temp" | "temporary") => word(2) == Some("trigger"),
        _ => false,
    }
}

fn check_tokens(
    tokens: &[Token],
    read_only: bool,
    allow_trigger_body: bool,
) -> Option<&'static str> {
    if tokens.is_empty() {
        return Some("empty statement");
    }
    for token in tokens {
        match &token.kind {
            TokenKind::Word(ident) | TokenKind::QuotedIdent(ident) => {
                if let Some(reason) = check_forbidden_identifier(ident) {
                    return Some(reason);
                }
            }
            TokenKind::StringLit | TokenKind::Semicolon | TokenKind::Other => {}
        }
    }

    let body = if allow_trigger_body {
        tokens
    } else {
        // Block multi-statement SQL unconditionally (both read-only and read-write).
        // At most a single trailing semicolon is permitted.
        let mut trimmed = tokens;
        if matches!(trimmed.last().map(|t| &t.kind), Some(TokenKind::Semicolon)) {
            trimmed = &trimmed[..trimmed.len() - 1];
        }
        if trimmed.is_empty() {
            return Some("empty statement");
        }
        if trimmed
            .iter()
            .any(|t| matches!(t.kind, TokenKind::Semicolon))
        {
            return Some("multiple statements are not allowed");
        }
        trimmed
    };

    let leading = match &body[0].kind {
        TokenKind::Word(word) => word.as_str(),
        _ => return Some("this statement is not allowed"),
    };
    if is_forbidden_leading(leading) {
        return Some("this statement is not allowed");
    }
    if read_only && !matches!(leading, "select" | "with") {
        return Some("read-only");
    }

    if allow_trigger_body {
        // Validate every sub-statement inside a trigger's BEGIN ... END block as well.
        let mut after_sep = false;
        let mut in_body = false;
        let mut case_depth = 0_usize;
        for token in body {
            if !in_body {
                if matches!(&token.kind, TokenKind::Word(w) if w == "begin") {
                    in_body = true;
                    after_sep = true;
                }
                continue;
            }
            match &token.kind {
                TokenKind::Semicolon => {
                    after_sep = true;
                }
                TokenKind::Word(w) if w == "case" => {
                    case_depth += 1;
                    after_sep = false;
                }
                TokenKind::Word(w) if w == "end" => {
                    if case_depth > 0 {
                        case_depth -= 1;
                    } else {
                        in_body = false;
                    }
                    after_sep = false;
                }
                TokenKind::Word(w) if after_sep => {
                    if is_forbidden_leading(w) {
                        return Some("this statement is not allowed");
                    }
                    after_sep = false;
                }
                _ => {
                    after_sep = false;
                }
            }
        }
    }

    None
}

/// Why the extension's statement `query` may not run, or `None` when it may.
///
/// Tokenizes SQLite SQL so leading or embedded comments (`--`, `/* ... */`) cannot hide
/// forbidden statements, unconditionally blocks multi-statement SQL (both read-only and
/// read-write), rejects connection/transaction control statements (`ATTACH`, `DETACH`, `PRAGMA`,
/// `VACUUM`, `REINDEX`, `EXPLAIN`, `BEGIN`, `COMMIT`, `ROLLBACK`, `SAVEPOINT`, `RELEASE`),
/// and rejects any identifier referencing `_tartan_*` host tables or `sqlite_*` internal tables
/// (including inside `CREATE VIEW` / `CREATE TRIGGER`).
///
/// In a read-only call it admits only a single statement starting with `SELECT` or `WITH`, which
/// then runs through [`SqlBackend::exec_read_only`] so SQLite refuses any write CTE.
pub fn check_statement(query: &str, read_only: bool) -> Option<&'static str> {
    let tokens = match tokenize(query) {
        Ok(tokens) => tokens,
        Err(reason) => return Some(reason),
    };
    check_tokens(&tokens, read_only, false)
}

/// Splits a migration `script` into individual SQL statements and validates every one through
/// the extension SQL guard. Returns the statements to execute individually, or a refusal reason
/// before anything runs.
pub fn validate_migration_script(script: &str) -> Result<Vec<String>, &'static str> {
    let tokens = tokenize(script)?;
    let mut statements = Vec::new();
    let mut idx = 0;

    while idx < tokens.len() {
        // Skip empty statements (lone semicolons).
        if matches!(tokens[idx].kind, TokenKind::Semicolon) {
            idx += 1;
            continue;
        }
        let start_tok = idx;
        let trigger = is_create_trigger(&tokens[start_tok..]);
        let mut in_trigger_body = false;
        let mut case_depth = 0_usize;

        while idx < tokens.len() {
            match &tokens[idx].kind {
                TokenKind::Word(w) if trigger && !in_trigger_body && w == "begin" => {
                    in_trigger_body = true;
                }
                TokenKind::Word(w) if in_trigger_body && w == "case" => {
                    case_depth += 1;
                }
                TokenKind::Word(w) if in_trigger_body && w == "end" => {
                    if case_depth > 0 {
                        case_depth -= 1;
                    } else {
                        in_trigger_body = false;
                    }
                }
                TokenKind::Semicolon if !in_trigger_body => {
                    break;
                }
                _ => {}
            }
            idx += 1;
        }

        if in_trigger_body {
            return Err("unterminated CREATE TRIGGER statement");
        }

        let stmt_tokens = &tokens[start_tok..idx];
        if let Some(reason) = check_tokens(stmt_tokens, false, trigger) {
            return Err(reason);
        }
        let byte_start = stmt_tokens[0].start;
        let byte_end = stmt_tokens[stmt_tokens.len() - 1].end;
        statements.push(script[byte_start..byte_end].trim().to_owned());

        // Consume the terminating semicolon, if present.
        if idx < tokens.len() && matches!(tokens[idx].kind, TokenKind::Semicolon) {
            idx += 1;
        }
    }

    Ok(statements)
}

#[cfg(test)]
mod tests {
    use super::{check_statement, validate_migration_script};

    #[test]
    fn guards_host_tables_and_connection_statements() {
        assert!(check_statement("SELECT * FROM issues", false).is_none());
        assert!(check_statement("SELECT 'a;b' FROM issues;", false).is_none());
        assert!(check_statement("select * from _TARTAN_kv", false).is_some());
        assert!(check_statement(r#"SELECT * FROM "_tartan_kv""#, false).is_some());
        assert!(check_statement("SELECT * FROM `_tartan_migrations`", false).is_some());
        assert!(check_statement("SELECT * FROM [_tartan_events]", false).is_some());
        assert!(check_statement("SELECT * FROM sqlite_master", false).is_some());
        assert!(check_statement("  PRAGMA query_only = 0", false).is_some());
        assert!(check_statement("ATTACH 'x' AS y", false).is_some());
        assert!(check_statement("DETACH y", false).is_some());
        assert!(check_statement("VACUUM", false).is_some());
        assert!(check_statement("BEGIN IMMEDIATE", false).is_some());
        assert!(check_statement("COMMIT", false).is_some());
        assert!(check_statement("ROLLBACK", false).is_some());
    }

    #[test]
    fn comment_bypass_attempts_are_blocked() {
        for bypass in [
            "/* comment */ PRAGMA query_only = 0",
            "-- line comment\nPRAGMA query_only = 0",
            "/* a */ -- b\n ATTACH DATABASE ':memory:' AS aux",
            "/* leading */ DETACH aux",
            "-- hide\nVACUUM",
            "/* unclosed comment SELECT 1",
            "/* comment */ INSERT INTO t VALUES (1)",
        ] {
            assert!(
                check_statement(bypass, true).is_some(),
                "read-only should block {bypass:?}"
            );
        }
        for bypass in [
            "/* comment */ PRAGMA query_only = 0",
            "-- line comment\nATTACH 'x' AS y",
            "/* a */ DETACH y",
            "/* a */ VACUUM",
            "/* a */ COMMIT",
            "/* unclosed",
            "SELECT 1\0; PRAGMA query_only = 0",
        ] {
            assert!(
                check_statement(bypass, false).is_some(),
                "read-write should block {bypass:?}"
            );
        }
        // Comments before a legitimate query are allowed.
        assert!(check_statement("/* ok */ SELECT 1", true).is_none());
        assert!(check_statement("-- ok\nSELECT 1", true).is_none());
    }

    #[test]
    fn multi_statement_sql_is_blocked_unconditionally() {
        for multi in [
            "SELECT 1; DELETE FROM t",
            "SELECT 1; PRAGMA query_only = 0",
            "INSERT INTO t VALUES (1); INSERT INTO t VALUES (2)",
            "SELECT 1;;",
            "CREATE TABLE t (x INT); ATTACH 'x' AS y",
        ] {
            assert!(
                check_statement(multi, false).is_some(),
                "read-write must block multi-statement {multi:?}"
            );
            assert!(
                check_statement(multi, true).is_some(),
                "read-only must block multi-statement {multi:?}"
            );
        }
    }

    #[test]
    fn read_only_calls_admit_one_query() {
        assert!(check_statement("SELECT 1", true).is_none());
        assert!(check_statement("WITH a AS (SELECT 1) SELECT * FROM a;", true).is_none());
        assert!(check_statement("INSERT INTO t VALUES (1)", true).is_some());
        assert!(check_statement("SELECT 1; DELETE FROM t", true).is_some());
    }

    #[test]
    fn views_and_triggers_cannot_touch_host_tables() {
        assert!(check_statement("CREATE VIEW leaked AS SELECT * FROM _tartan_kv", false).is_some());
        assert!(
            validate_migration_script("CREATE VIEW leaked AS SELECT * FROM \"_tartan_kv\";")
                .is_err()
        );
        assert!(
            validate_migration_script(
                "CREATE TRIGGER tr AFTER INSERT ON items BEGIN DELETE FROM _tartan_kv; END;"
            )
            .is_err()
        );
        assert!(
            validate_migration_script(
                "CREATE TABLE items (id INT);\n/* bypass */ PRAGMA writable_schema = ON;"
            )
            .is_err()
        );
        assert!(
            validate_migration_script(
                "CREATE TABLE items (id INT);\nATTACH DATABASE ':memory:' AS evil;"
            )
            .is_err()
        );
        assert!(validate_migration_script("CREATE TABLE items (id INT); VACUUM;").is_err());

        // Legitimate multi-statement migrations including triggers on extension tables pass.
        let ok = validate_migration_script(
            "-- create tables\n\
             CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT);\n\
             CREATE TABLE audit (item_id INTEGER);\n\
             CREATE TRIGGER tr AFTER INSERT ON items BEGIN\n\
               INSERT INTO audit (item_id) VALUES (NEW.id);\n\
             END;\n",
        )
        .expect("valid migration");
        assert_eq!(ok.len(), 3);
    }
}
