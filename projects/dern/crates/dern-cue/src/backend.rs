//! In-process CUE evaluation with rscue, entirely in memory.
//!
//! A vault module and its generated items file are held in [`OverlayFs`], a
//! read-only [`FileSystem`] that lives only in memory and wipes every file on
//! drop. rscue's loader is opened with `with_offline_fs`, so it reads only
//! from that file system and resolves no module through a registry: nothing
//! is read from, or written to, disk or the network.
//!
//! rscue has no hooks for cancellation or output limits, so this module adds
//! them around it: the sources are capped in size, evaluation runs on its own
//! thread with a deadline, export goes through a writer that refuses to grow
//! past the output budget, and the exported JSON is checked for depth and
//! node count. A thread cannot be stopped, so one that outlives its deadline
//! keeps running; while too many of those are still running for one config
//! module, that module's evaluations are refused rather than piling up more of
//! them, and a larger process-wide cap bounds them all.

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::BuildHasher;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use rscue_core::vfs::FileMetadata;
use rscue_core::{
    BottomInfo, DirEntry, FileSystem, Severity, SourceFile, SourceMap, ValueKind, ValueView,
    VfsError, VfsErrorKind,
};
use rscue_evaluator::{EvalOptions, EvalOutput};
use rscue_export::{ExportError, Exporter, FormatWriter, JsonExporter, JsonOptions};
use rscue_loader::{CueCacheLayout, CueModFileParser, LoadOptions, ModFileParser};
use zeroize::Zeroizing;

/// Default evaluation timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// Longest evaluation timeout accepted.
const MAX_TIMEOUT: Duration = Duration::from_secs(60);

/// Default maximum JSON output size (16 MiB).
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// Largest JSON output size accepted (64 MiB).
const MAX_ALLOWED_OUTPUT_BYTES: usize = 64 * 1024 * 1024;

/// Deepest JSON nesting accepted in the evaluated value.
const MAX_JSON_DEPTH: usize = 64;

/// Most JSON nodes (values and struct fields) accepted in the evaluated value.
const MAX_VALUE_NODES: usize = 250_000;

/// Largest total size of the module and generated sources (32 MiB). Bigger
/// input is refused before an evaluation thread is started.
const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;

/// Most evaluation threads of one config module that may still be running
/// after their caller gave up at the deadline. While this many are left over,
/// that module's evaluations are refused, so one vault's timed-out work cannot
/// pile up, while vaults with other configs carry on.
const MAX_ABANDONED_EVALUATIONS_PER_MODULE: usize = 2;

/// Most timed-out evaluation threads left running in the whole process, a
/// backstop for an owner who keeps changing their config to dodge the
/// per-module cap. Only past this are other modules' evaluations refused.
const MAX_ABANDONED_EVALUATIONS: usize = 16;

/// Most errors reported from one evaluation.
const MAX_REPORTED_ERRORS: usize = 32;

/// Stack for the evaluation thread: rscue's loader and parser recurse. The
/// same size rscue gives its own evaluation threads.
const EVAL_THREAD_STACK: usize = 32 * 1024 * 1024;

/// Deepest bracket/interpolation nesting accepted in module source. rscue's
/// parser recurses per level and overflows the stack (aborting the process)
/// on deeply nested lists before its own 4096 limit applies.
const MAX_SOURCE_NESTING: usize = 256;

/// Where the overlay is mounted. It exists only inside [`OverlayFs`]; error
/// messages show it as `<vault>`.
const OVERLAY_ROOT: &str = "/__dern_inmem_overlay__";

/// The module file every overlay must carry.
const MODULE_FILE: &str = "cue.mod/module.cue";

/// Errors from evaluating an overlay, mirroring the old Go bridge's codes.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The overlay itself is malformed (paths, module file).
    #[error("invalid CUE request: {0}")]
    InvalidInput(String),
    /// The module needs a CUE registry, which is never contacted.
    #[error("CUE registry error: {0}")]
    Registry(String),
    /// CUE failed to load, parse or validate the module and items.
    #[error("CUE evaluation failed: {0}")]
    Evaluation(String),
    /// Evaluation exceeded the time or output limit.
    #[error("CUE resource limit exceeded: {0}")]
    Limit(String),
    /// The evaluator failed internally (a panic, or a lost worker).
    #[error("CUE evaluator error: {0}")]
    Internal(String),
}

/// Options for [`evaluate_overlay`].
#[derive(Debug, Clone)]
pub struct OverlayOptions {
    /// CUE package to evaluate.
    pub package_name: String,
    /// Wall-clock limit for one evaluation (clamped to 1ms..=60s).
    pub timeout: Duration,
    /// Maximum serialized JSON output (clamped to 1..=64 MiB).
    pub max_output_bytes: usize,
}

/// Rejects anything but a plain relative path of named components.
fn validate_overlay_rel_path(rel: &str) -> Result<(), BackendError> {
    if rel.is_empty() || rel.starts_with('/') || rel.contains(['\\', ':', '\0']) {
        return Err(BackendError::InvalidInput(format!(
            "invalid overlay path {rel:?}"
        )));
    }
    if rel
        .split('/')
        .any(|p| p.is_empty() || p == "." || p == "..")
    {
        return Err(BackendError::InvalidInput(format!(
            "invalid overlay path component in {rel:?}"
        )));
    }
    Ok(())
}

/// Read-only in-memory file system holding the overlay. Contents are wiped
/// when it is dropped. Paths outside it do not exist, whatever is on disk.
struct OverlayFs {
    files: BTreeMap<PathBuf, Zeroizing<Vec<u8>>>,
    dirs: BTreeSet<PathBuf>,
}

impl OverlayFs {
    fn new(root: &Path) -> Self {
        let mut fs = Self {
            files: BTreeMap::new(),
            dirs: BTreeSet::new(),
        };
        fs.add_dir(root);
        fs
    }

    fn add_dir(&mut self, path: &Path) {
        let mut cur = Some(path);
        while let Some(p) = cur {
            if !self.dirs.insert(p.to_path_buf()) {
                break;
            }
            cur = p.parent();
        }
    }

    fn add_file(&mut self, path: PathBuf, content: Zeroizing<Vec<u8>>) {
        if let Some(parent) = path.parent() {
            self.add_dir(parent);
        }
        self.files.insert(path, content);
    }

    fn not_found(path: &Path) -> VfsError {
        VfsError::new(VfsErrorKind::NotFound, path, "file not found")
    }
}

/// Lexically normalizes `path` (no symlinks exist in the overlay).
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for comp in path.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(seg) => out.push(seg),
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    out
}

impl FileSystem for OverlayFs {
    fn read_to_string(&self, path: &Path) -> Result<String, VfsError> {
        let bytes = self.read_bytes(path)?;
        String::from_utf8(bytes).map_err(|e| {
            // Wipe the rejected copy too.
            let _wipe = Zeroizing::new(e.into_bytes());
            VfsError::new(VfsErrorKind::InvalidUtf8, path, "invalid UTF-8")
        })
    }

    fn read_bytes(&self, path: &Path) -> Result<Vec<u8>, VfsError> {
        self.read_bytes_limited(path, usize::MAX)
    }

    fn read_bytes_limited(&self, path: &Path, limit: usize) -> Result<Vec<u8>, VfsError> {
        let norm = normalize(path);
        if let Some(data) = self.files.get(&norm) {
            return Ok(data[..data.len().min(limit)].to_vec());
        }
        if self.dirs.contains(&norm) {
            return Err(VfsError::new(
                VfsErrorKind::IsADirectory,
                path,
                "path is a directory",
            ));
        }
        Err(Self::not_found(path))
    }

    fn symlink_metadata(&self, path: &Path) -> Result<FileMetadata, VfsError> {
        let norm = normalize(path);
        if let Some(data) = self.files.get(&norm) {
            return Ok(FileMetadata::File {
                len: data.len() as u64,
            });
        }
        if self.dirs.contains(&norm) {
            return Ok(FileMetadata::Directory);
        }
        Err(Self::not_found(path))
    }

    fn exists(&self, path: &Path) -> bool {
        let norm = normalize(path);
        self.files.contains_key(&norm) || self.dirs.contains(&norm)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.contains(&normalize(path))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<DirEntry>, VfsError> {
        let norm = normalize(path);
        if self.files.contains_key(&norm) {
            return Err(VfsError::new(
                VfsErrorKind::NotADirectory,
                path,
                "path is a file, not a directory",
            ));
        }
        if !self.dirs.contains(&norm) {
            return Err(Self::not_found(path));
        }
        let entry = |p: &PathBuf, is_dir: bool| DirEntry {
            path: p.clone(),
            file_name: p
                .file_name()
                .map_or_default(|n| n.to_string_lossy().into_owned()),
            is_dir,
            is_file: !is_dir,
        };
        let mut entries: Vec<DirEntry> = self
            .dirs
            .iter()
            .filter(|d| *d != &norm && d.parent() == Some(norm.as_path()))
            .map(|d| entry(d, true))
            .chain(
                self.files
                    .keys()
                    .filter(|f| f.parent() == Some(norm.as_path()))
                    .map(|f| entry(f, false)),
            )
            .collect();
        entries.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        Ok(entries)
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, VfsError> {
        let norm = normalize(path);
        if self.exists(&norm) {
            Ok(norm)
        } else {
            Err(VfsError::new(
                VfsErrorKind::NotFound,
                path,
                "path does not exist",
            ))
        }
    }
}

/// JSON sink that wipes every buffer it outgrows and refuses to pass `max`.
struct BudgetWriter {
    buf: Zeroizing<Vec<u8>>,
    max: usize,
}

impl BudgetWriter {
    fn new(max: usize) -> Self {
        Self {
            buf: Zeroizing::new(Vec::with_capacity(max.min(64 * 1024))),
            max,
        }
    }

    fn push(&mut self, bytes: &[u8]) -> Result<(), ExportError> {
        let needed = self.buf.len().saturating_add(bytes.len());
        if needed > self.max {
            return Err(ExportError::Io(format!(
                "CUE value exceeds output limit ({} bytes)",
                self.max
            )));
        }
        if needed > self.buf.capacity() {
            // Grow by hand so the outgrown buffer is wiped, not just freed.
            let cap = needed
                .max(self.buf.capacity().saturating_mul(2))
                .min(self.max);
            let mut grown = Zeroizing::new(Vec::with_capacity(cap));
            grown.extend_from_slice(&self.buf);
            self.buf = grown;
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }
}

impl FormatWriter for BudgetWriter {
    fn write_str(&mut self, s: &str) -> Result<(), ExportError> {
        self.push(s.as_bytes())
    }

    fn write_bytes_raw(&mut self, bytes: &[u8]) -> Result<(), ExportError> {
        self.push(bytes)
    }
}

/// Replaces the virtual overlay root in rscue messages, as the Go bridge did.
fn scrub_root(message: &str) -> String {
    message.replace(OVERLAY_ROOT, "<vault>")
}

/// Where `span` points, as `<vault>/file.cue:line:col`, when it is known.
fn location(output: &EvalOutput, span: rscue_core::Span) -> Option<String> {
    if span.start == 0 && span.end == 0 {
        return None;
    }
    let file = output.source_map.get_file(span.file)?;
    let lc = file.line_col(span.start);
    Some(format!("{}:{}:{}", file.path(), lc.line, lc.col))
}

fn push_error(out: &mut Vec<String>, output: &EvalOutput, path: &str, info: &BottomInfo<'_>) {
    let mut line = if path.is_empty() {
        info.message.to_string()
    } else {
        format!("{path}: {}", info.message)
    };
    if let Some(loc) = location(output, info.span) {
        let _ = std::fmt::Write::write_fmt(&mut line, format_args!(" ({loc})"));
    }
    out.push(line);
}

/// Collects hard errors (conflicts, failed constraints) anywhere a final
/// value is required: regular, hidden and definition fields, but not
/// optional ones; and required (`!`) data fields that were never given.
/// Incomplete values are not errors here; they export as `null`, as Go's
/// `Validate(cue.Final())` + `Decode` did. `in_data` is false inside
/// definitions and hidden fields.
fn collect_hard_errors(
    value: &dyn ValueView,
    output: &EvalOutput,
    path: &mut Vec<String>,
    depth: usize,
    in_data: bool,
    out: &mut Vec<String>,
) {
    if out.len() >= MAX_REPORTED_ERRORS || depth > MAX_JSON_DEPTH * 4 {
        return;
    }
    match value.kind() {
        ValueKind::Bottom => {
            let joined = path.join(".");
            match value.bottom_info() {
                // Reference cycles stay errors: Go calls `a: b, b: a`
                // incomplete, but rscue cannot tell it from a cycle Go
                // refuses (`len: len(x)`), so it errs on the strict side.
                Some(info) if info.kind.is_incomplete() => {}
                Some(info) => push_error(out, output, &joined, &info),
                None => out.push(format!("{joined}: _|_")),
            }
        }
        ValueKind::Struct => {
            for i in 0..value.struct_len() {
                let Some((info, child)) = value.struct_field(i) else {
                    continue;
                };
                if info.is_optional {
                    continue;
                }
                path.push(info.label.clone());
                if info.is_required && in_data && info.is_exported_data() {
                    // `a!: T` never given: Go's `Validate(cue.Final())`
                    // refuses it, where rscue's lenient export would emit null.
                    out.push(format!(
                        "{}: field is required but not present",
                        path.join(".")
                    ));
                } else {
                    let child_in_data = in_data && info.is_exported_data();
                    collect_hard_errors(child, output, path, depth + 1, child_in_data, out);
                }
                path.pop();
            }
        }
        ValueKind::List => {
            for i in 0..value.list_len() {
                if let Some(child) = value.list_elem(i) {
                    path.push(i.to_string());
                    collect_hard_errors(child, output, path, depth + 1, in_data, out);
                    path.pop();
                }
            }
        }
        ValueKind::Disjunction => {
            if let Some(default) = value.default_view() {
                collect_hard_errors(default, output, path, depth + 1, in_data, out);
            }
        }
        _ => {}
    }
}

/// Checks nesting depth and node count, matching the Go bridge's budgets.
fn check_shape(value: &serde_json::Value) -> Result<(), BackendError> {
    fn walk(v: &serde_json::Value, depth: usize, nodes: &mut usize) -> Result<(), BackendError> {
        if depth > MAX_JSON_DEPTH {
            return Err(BackendError::Limit(format!(
                "CUE structure exceeds max depth ({MAX_JSON_DEPTH})"
            )));
        }
        *nodes += 1;
        if *nodes > MAX_VALUE_NODES {
            return Err(BackendError::Limit(format!(
                "CUE value exceeds node limit ({MAX_VALUE_NODES})"
            )));
        }
        match v {
            serde_json::Value::Object(m) => m.values().try_for_each(|c| walk(c, depth + 1, nodes)),
            serde_json::Value::Array(a) => a.iter().try_for_each(|c| walk(c, depth + 1, nodes)),
            _ => Ok(()),
        }
    }
    walk(value, 0, &mut 0)
}

/// Writes integral floats (`1.0`, `1e3`) as integers, as the Go bridge did
/// (it decoded numbers into `float64` before marshalling them).
fn integral_floats_as_ints(value: serde_json::Value) -> serde_json::Value {
    use serde_json::Value;
    /// Integers up to 2^53 convert exactly between `f64` and `i64`.
    const EXACT: f64 = 9_007_199_254_740_992.0;
    match value {
        Value::Number(n) if n.is_f64() => match n.as_f64() {
            #[allow(clippy::cast_possible_truncation)]
            Some(f) if f.fract() == 0.0 && f.abs() <= EXACT => Value::from(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(integral_floats_as_ints).collect()),
        Value::Object(m) => Value::Object(
            m.into_iter()
                .map(|(k, v)| (k, integral_floats_as_ints(v)))
                .collect(),
        ),
        other => other,
    }
}

/// Where [`source_nesting_depth`] is in the source.
enum NestingContext {
    /// Code; for an interpolation, the bracket depth that closes it.
    Code(Option<usize>),
    /// Single-line string: quote byte, number of `#`s.
    Line(u8, usize),
    /// Multi-line string: quote byte, number of `#`s, and whether only
    /// spaces and tabs precede this point on its line, the one place rscue
    /// accepts the closing delimiter.
    Block(u8, usize, bool),
}

/// Whether `hashes` `#`s start at `k`.
fn hashes_at(b: &[u8], k: usize, hashes: usize) -> bool {
    (0..hashes).all(|h| b.get(k + h) == Some(&b'#'))
}

/// Scans a string opening at `i` (`#`s, then a quote) the way rscue's lexer
/// does. Returns where scanning resumes and the string entered, if it does
/// not end within the opening itself.
fn open_string(b: &[u8], i: usize) -> (usize, Option<NestingContext>) {
    let mut j = i;
    while j < b.len() && b[j] == b'#' {
        j += 1;
    }
    let hashes = j - i;
    let Some(&q @ (b'"' | b'\'')) = b.get(j) else {
        return (j.max(i + 1), None);
    };
    let quotes = (j..j + 3).take_while(|&k| b.get(k) == Some(&q)).count();
    let after = j + quotes;
    match quotes {
        // `#"""#`: a whole string holding one quote.
        3 if hashes > 0 && hashes_at(b, after, hashes) => (after + hashes, None),
        3 if b.get(after) == Some(&b'\n') => {
            (after + 1, Some(NestingContext::Block(q, hashes, true)))
        }
        3 if b.get(after) == Some(&b'\r') && b.get(after + 1) == Some(&b'\n') => {
            (after + 2, Some(NestingContext::Block(q, hashes, true)))
        }
        // rscue requires a newline after the opening quotes and otherwise
        // ends the string there.
        3 => (after, None),
        // `""` or `#""#`: an empty string.
        2 if hashes_at(b, after, hashes) => (after + hashes, None),
        _ => (j + 1, Some(NestingContext::Line(q, hashes))),
    }
}

/// Deepest nesting of brackets and string interpolations in CUE `src`.
///
/// A small lexer: it skips comments and string contents (including raw
/// `#"..."#` and multi-line strings) but follows `\(...)` interpolations
/// back into code, so nesting hidden inside strings still counts. Where a
/// string starts and ends follows rscue's lexer exactly, since any
/// disagreement lets code the parser recurses on hide inside a "string".
fn source_nesting_depth(src: &str) -> usize {
    use NestingContext::{Block, Code, Line};
    let b = src.as_bytes();
    let mut stack = vec![Code(None)];
    let mut depth = 0usize;
    let mut max = 0usize;
    let mut i = 0;
    while i < b.len() {
        match stack.last_mut() {
            Some(Code(close_at)) => {
                let close_at = *close_at;
                match b[i] {
                    b'/' if b.get(i + 1) == Some(&b'/') => {
                        while i < b.len() && b[i] != b'\n' {
                            i += 1;
                        }
                        continue;
                    }
                    b'(' | b'[' | b'{' => {
                        depth += 1;
                        max = max.max(depth);
                    }
                    b')' | b']' | b'}' => {
                        if b[i] == b')' && close_at == Some(depth) {
                            // End of an interpolation: back into the string.
                            stack.pop();
                        }
                        depth = depth.saturating_sub(1);
                    }
                    b'#' | b'"' | b'\'' => {
                        let (next, string) = open_string(b, i);
                        stack.extend(string);
                        i = next;
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            Some(Line(q, hashes)) => {
                let (q, hashes) = (*q, *hashes);
                if b[i] == b'\n' {
                    // rscue's lexer ends an unterminated single-line string
                    // at the newline and parses on, so do the same here.
                    stack.pop();
                    continue;
                }
                if b[i] == b'\\' && hashes_at(b, i + 1, hashes) {
                    let k = i + 1 + hashes;
                    if b.get(k) == Some(&b'(') {
                        // Interpolation: code until the matching `)`.
                        depth += 1;
                        max = max.max(depth);
                        stack.push(Code(Some(depth)));
                    } else if b.get(k) == Some(&b'\n') {
                        // A single-line string cannot escape its newline.
                        i = k;
                        continue;
                    }
                    i = k + 1;
                    continue;
                }
                if b[i] == q && hashes_at(b, i + 1, hashes) {
                    stack.pop();
                    i += 1 + hashes;
                    continue;
                }
                i += 1;
            }
            Some(Block(q, hashes, close_allowed)) => {
                let (q, hashes) = (*q, *hashes);
                if matches!(b[i], b'\r' | b' ' | b'\t' | b'\n') {
                    *close_allowed |= b[i] == b'\n';
                    i += 1;
                    continue;
                }
                if *close_allowed
                    && (i..i + 3).all(|k| b.get(k) == Some(&q))
                    && hashes_at(b, i + 3, hashes)
                {
                    stack.pop();
                    i += 3 + hashes;
                    continue;
                }
                // Anything else on the line, NUL included, rules out a close
                // until the next newline, as it does in rscue. So does
                // resuming the string after an interpolation.
                *close_allowed = false;
                if b[i] == b'\\' && hashes_at(b, i + 1, hashes) {
                    let k = i + 1 + hashes;
                    let newline = match b.get(k..k + 2) {
                        Some([b'\r', b'\n']) => 2,
                        _ => usize::from(b.get(k) == Some(&b'\n')),
                    };
                    // An escaped newline starts a line the delimiter may end.
                    *close_allowed = newline > 0;
                    if b.get(k) == Some(&b'(') {
                        // Interpolation: code until the matching `)`.
                        depth += 1;
                        max = max.max(depth);
                        stack.push(Code(Some(depth)));
                    }
                    i = k + newline.max(1);
                    continue;
                }
                i += 1;
            }
            None => break,
        }
    }
    max
}

/// Builds the overlay, refusing bad paths and any registry dependency.
fn build_overlay(
    root: &Path,
    module: &BTreeMap<String, String>,
    generated: &[(&str, &Zeroizing<String>)],
) -> Result<OverlayFs, BackendError> {
    let names: Vec<&str> = module
        .keys()
        .map(String::as_str)
        .chain(generated.iter().map(|(n, _)| *n))
        .collect();
    if names.is_empty() {
        return Err(BackendError::InvalidInput(
            "overlay files map cannot be empty".into(),
        ));
    }
    let mut seen_lower = BTreeMap::new();
    for rel in &names {
        validate_overlay_rel_path(rel)?;
        if let Some(prev) = seen_lower.insert(rel.to_ascii_lowercase(), *rel) {
            return Err(BackendError::InvalidInput(format!(
                "case-insensitive file collision: {prev:?} and {rel:?}"
            )));
        }
    }
    let source_bytes = module
        .values()
        .map(String::len)
        .chain(generated.iter().map(|(_, content)| content.len()))
        .fold(0usize, usize::saturating_add);
    if source_bytes > MAX_SOURCE_BYTES {
        return Err(BackendError::Limit(format!(
            "CUE sources exceed {MAX_SOURCE_BYTES} bytes"
        )));
    }
    for (rel, src) in module {
        if source_nesting_depth(src) > MAX_SOURCE_NESTING {
            return Err(BackendError::Limit(format!(
                "{rel} nests deeper than {MAX_SOURCE_NESTING} levels"
            )));
        }
    }
    let Some(module_src) = module.get(MODULE_FILE) else {
        return Err(BackendError::InvalidInput(format!("missing {MODULE_FILE}")));
    };
    let mod_file = CueModFileParser
        .parse_mod_file(&root.join(MODULE_FILE), module_src)
        .map_err(|e| {
            BackendError::InvalidInput(scrub_root(&format!("invalid {MODULE_FILE}: {e}")))
        })?;
    if mod_file.language.is_none() {
        // Go's `modfile.Parse` requires it; rscue's parser does not.
        return Err(BackendError::InvalidInput(format!(
            "invalid {MODULE_FILE}: no language version declared in module.cue"
        )));
    }
    if !mod_file.deps.is_empty() {
        return Err(BackendError::Registry(
            "external CUE registry dependencies are disabled".into(),
        ));
    }

    let mut fs = OverlayFs::new(root);
    for (rel, content) in module {
        fs.add_file(root.join(rel), Zeroizing::new(content.as_bytes().to_vec()));
    }
    for (rel, content) in generated {
        fs.add_file(root.join(rel), Zeroizing::new(content.as_bytes().to_vec()));
    }
    Ok(fs)
}

/// Loads, evaluates and exports the overlay on the current thread.
fn evaluate_in(
    root: &Path,
    fs: OverlayFs,
    package: &str,
    max_output_bytes: usize,
) -> Result<serde_json::Value, BackendError> {
    let mut options = EvalOptions::new().with_package(package);
    options.export_data_only = true;
    // Never consult `$CUE_CACHE_DIR`/`$HOME`: point the module cache at a
    // directory that does not exist inside the overlay.
    options.load_options = LoadOptions {
        cache_roots: vec![CueCacheLayout::from_mod_dir(
            root.join("cue.mod/__no_cache__"),
        )],
        writable_cache: None,
        ..LoadOptions::default()
    };

    // `.:vault` selects the package and ignores files of any other, as Go's
    // `load.Config.Package` did (rscue does not act on `package_name`).
    let target = format!(".:{package}");
    let output = rscue_evaluator::CueEvaluator::new()
        .eval_fs(fs, root, &[target.as_str()], &options)
        .map_err(|e| BackendError::Evaluation(scrub_root(&e.to_string())))?;

    let mut errors: Vec<String> = output
        .diagnostics
        .iter()
        .chain(output.value.diagnostics())
        .filter(|d| d.severity == Severity::Error)
        .take(MAX_REPORTED_ERRORS)
        .map(|d| match location(&output, d.span) {
            Some(loc) => format!("{} ({loc})", d.message),
            None => d.message.clone(),
        })
        .collect();
    if errors.is_empty() {
        collect_hard_errors(
            &output.value,
            &output,
            &mut Vec::new(),
            0,
            true,
            &mut errors,
        );
    }
    if !errors.is_empty() {
        errors.dedup();
        return Err(BackendError::Evaluation(scrub_root(&errors.join("\n"))));
    }

    let mut writer = BudgetWriter::new(max_output_bytes);
    JsonExporter::new(JsonOptions::compact().with_lenient(true))
        .export_to(&output.value, &mut writer)
        .map_err(|e| match e {
            ExportError::Io(msg) => BackendError::Limit(msg),
            other => BackendError::Evaluation(scrub_root(&other.to_string())),
        })?;
    drop(output);

    let value: serde_json::Value = serde_json::from_slice(&writer.buf).map_err(|e| {
        if e.to_string().starts_with("recursion limit exceeded") {
            BackendError::Limit(format!(
                "CUE structure exceeds max depth ({MAX_JSON_DEPTH})"
            ))
        } else {
            BackendError::Internal(format!("rscue exported invalid JSON: {e}"))
        }
    })?;
    check_shape(&value)?;
    Ok(integral_floats_as_ints(value))
}

/// Counts evaluation threads still running after their caller timed out,
/// per config module and in total.
struct AbandonedEvaluations {
    counts: Mutex<AbandonedCounts>,
    hasher: OnceLock<RandomState>,
    per_module_limit: usize,
    total_limit: usize,
}

struct AbandonedCounts {
    total: usize,
    /// Keyed by [`AbandonedEvaluations::module_key`]; entries at zero are
    /// removed.
    per_module: Option<HashMap<u64, usize>>,
}

/// The process-wide counts used by [`evaluate_overlay`].
static ABANDONED_EVALUATIONS: AbandonedEvaluations = AbandonedEvaluations::new(
    MAX_ABANDONED_EVALUATIONS_PER_MODULE,
    MAX_ABANDONED_EVALUATIONS,
);

impl AbandonedEvaluations {
    const fn new(per_module_limit: usize, total_limit: usize) -> Self {
        Self {
            counts: Mutex::new(AbandonedCounts {
                total: 0,
                per_module: None,
            }),
            hasher: OnceLock::new(),
            per_module_limit,
            total_limit,
        }
    }

    /// Identifies the vault config `module` is. Hashed with a per-process
    /// random key, so a config cannot be crafted to share another's budget.
    fn module_key(&self, module: &BTreeMap<String, String>) -> u64 {
        self.hasher.get_or_init(RandomState::new).hash_one(module)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AbandonedCounts> {
        self.counts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Refuses to start an evaluation of `key` while too many timed-out ones
    /// still run, for that module or in the process.
    fn admit(&self, key: u64) -> Result<(), BackendError> {
        let counts = self.lock();
        let for_module = counts
            .per_module
            .as_ref()
            .and_then(|m| m.get(&key))
            .copied()
            .unwrap_or(0);
        // An internal error, not a limit: callers that retry subsets of the
        // items on evaluation failures must stop rather than start more work.
        if for_module >= self.per_module_limit {
            return Err(BackendError::Internal(
                "earlier evaluations of this vault config timed out and are still running; try again later"
                    .into(),
            ));
        }
        if counts.total >= self.total_limit {
            return Err(BackendError::Internal(
                "too many earlier CUE evaluations timed out and are still running; try again later"
                    .into(),
            ));
        }
        Ok(())
    }

    fn abandon(&self, key: u64) {
        let mut counts = self.lock();
        counts.total += 1;
        *counts
            .per_module
            .get_or_insert_with(HashMap::new)
            .entry(key)
            .or_insert(0) += 1;
    }

    fn release(&self, key: u64) {
        let mut counts = self.lock();
        counts.total = counts.total.saturating_sub(1);
        if let Some(per_module) = counts.per_module.as_mut()
            && let Some(count) = per_module.get_mut(&key)
        {
            *count = count.saturating_sub(1);
            if *count == 0 {
                per_module.remove(&key);
            }
        }
    }

    #[cfg(test)]
    fn running(&self) -> usize {
        self.lock().total
    }
}

/// Where one evaluation stands, shared by its caller and its thread so that
/// exactly one of them settles the abandoned count.
#[derive(Clone, Copy, PartialEq, Eq)]
enum EvaluationState {
    Running,
    Abandoned,
    Finished,
}

/// Held by the evaluation thread. Dropping it, when the thread returns or
/// unwinds, marks the evaluation finished and releases its abandoned slot.
struct EvaluationGuard<'a> {
    state: Arc<Mutex<EvaluationState>>,
    abandoned: &'a AbandonedEvaluations,
    module_key: u64,
}

impl Drop for EvaluationGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *state == EvaluationState::Abandoned {
            self.abandoned.release(self.module_key);
        }
        *state = EvaluationState::Finished;
    }
}

/// Evaluates `module` plus `generated` files in memory and returns the root
/// value as JSON.
pub fn evaluate_overlay(
    module: &BTreeMap<String, String>,
    generated: &[(&str, &Zeroizing<String>)],
    options: &OverlayOptions,
) -> Result<serde_json::Value, BackendError> {
    evaluate_overlay_at(Path::new(OVERLAY_ROOT), module, generated, options)
}

/// [`evaluate_overlay`] with the overlay mounted at `root` (tests mount it
/// over a real directory to prove the disk is never read).
pub(crate) fn evaluate_overlay_at(
    root: &Path,
    module: &BTreeMap<String, String>,
    generated: &[(&str, &Zeroizing<String>)],
    options: &OverlayOptions,
) -> Result<serde_json::Value, BackendError> {
    evaluate_overlay_limited(root, module, generated, options, &ABANDONED_EVALUATIONS)
}

/// [`evaluate_overlay_at`] counting timed-out threads in `abandoned`.
fn evaluate_overlay_limited(
    root: &Path,
    module: &BTreeMap<String, String>,
    generated: &[(&str, &Zeroizing<String>)],
    options: &OverlayOptions,
    abandoned: &'static AbandonedEvaluations,
) -> Result<serde_json::Value, BackendError> {
    let timeout = options.timeout.clamp(Duration::from_millis(1), MAX_TIMEOUT);
    let max_output_bytes = options.max_output_bytes.clamp(1, MAX_ALLOWED_OUTPUT_BYTES);
    // Keyed by the owner-written module alone: the items differ between the
    // subsets quarantine bisection retries, and must not reset the budget.
    let module_key = abandoned.module_key(module);
    abandoned.admit(module_key)?;
    let fs = build_overlay(root, module, generated)?;

    let (tx, rx) = mpsc::sync_channel(1);
    let root_owned = root.to_path_buf();
    let package = options.package_name.clone();
    let state = Arc::new(Mutex::new(EvaluationState::Running));
    let guard = EvaluationGuard {
        state: Arc::clone(&state),
        abandoned,
        module_key,
    };
    std::thread::Builder::new()
        .name("dern-cue-eval".into())
        .stack_size(EVAL_THREAD_STACK)
        .spawn(move || {
            let _guard = guard;
            let res = evaluate_in(&root_owned, fs, &package, max_output_bytes);
            let _ = tx.send(res);
        })
        .map_err(|e| BackendError::Internal(format!("spawning evaluation thread: {e}")))?;

    match rx.recv_timeout(timeout) {
        Ok(res) => res,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            if *state == EvaluationState::Running {
                *state = EvaluationState::Abandoned;
                abandoned.abandon(module_key);
            }
            Err(BackendError::Limit(format!(
                "CUE evaluation timed out after {}ms",
                timeout.as_millis()
            )))
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(BackendError::Internal(
            "CUE evaluation worker panicked".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> OverlayOptions {
        OverlayOptions {
            package_name: "vault".into(),
            timeout: DEFAULT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }

    fn module(extra: &[(&str, &str)]) -> BTreeMap<String, String> {
        let mut m = BTreeMap::from([(
            MODULE_FILE.to_owned(),
            "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n".to_owned(),
        )]);
        for (k, v) in extra {
            m.insert((*k).to_owned(), (*v).to_owned());
        }
        m
    }

    #[test]
    fn rejects_unsafe_overlay_paths() {
        for bad in [
            "",
            "/abs.cue",
            "../up.cue",
            "a/../b.cue",
            "./a.cue",
            "a//b.cue",
            "c:\\x.cue",
            "a\\b.cue",
            "nul\0.cue",
        ] {
            let m = module(&[(bad, "package vault\n")]);
            assert!(
                matches!(
                    evaluate_overlay(&m, &[], &opts()),
                    Err(BackendError::InvalidInput(_))
                ),
                "{bad:?}"
            );
        }
        let m = module(&[("A.cue", "package vault\n"), ("a.cue", "package vault\n")]);
        assert!(matches!(
            evaluate_overlay(&m, &[], &opts()),
            Err(BackendError::InvalidInput(_))
        ));
    }

    #[test]
    fn never_reads_the_disk_under_the_overlay_root() {
        // Mount the overlay over a real directory holding CUE files of the
        // same package, and a module cache; none of it may be seen.
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("leak.cue"),
            "package vault\nleak: \"disk\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/x.cue"), "package sub\nx: 1\n").unwrap();
        let m = module(&[("vault.cue", "package vault\na: \"memory\"\n")]);
        let out = evaluate_overlay_at(dir.path(), &m, &[], &opts()).unwrap();
        assert_eq!(out, serde_json::json!({"a": "memory"}));

        let m = module(&[(
            "vault.cue",
            "package vault\nimport \"dern.local/vault@v0/sub\"\na: sub.x\n",
        )]);
        assert!(evaluate_overlay_at(dir.path(), &m, &[], &opts()).is_err());
    }

    #[test]
    fn refuses_registry_dependencies_and_imports() {
        let m = module(&[
            (
                MODULE_FILE,
                "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\ndeps: \"example.com/x@v0\": v: \"v0.1.0\"\n",
            ),
            ("vault.cue", "package vault\n"),
        ]);
        assert!(matches!(
            evaluate_overlay(&m, &[], &opts()),
            Err(BackendError::Registry(_))
        ));
        // Importing an undeclared module is an evaluation error; no fetch.
        let m = module(&[(
            "vault.cue",
            "package vault\nimport \"example.com/x\"\na: x.Y\n",
        )]);
        assert!(evaluate_overlay(&m, &[], &opts()).is_err());
    }

    #[test]
    fn enforces_output_depth_and_time_budgets() {
        let m = module(&[(
            "vault.cue",
            "package vault\nimport \"strings\"\nbig: strings.Repeat(\"x\", 4096)\n",
        )]);
        let small = OverlayOptions {
            max_output_bytes: 1024,
            ..opts()
        };
        assert!(matches!(
            evaluate_overlay(&m, &[], &small),
            Err(BackendError::Limit(_))
        ));

        let mut deep = String::from("package vault\nd: ");
        for _ in 0..80 {
            deep.push_str("{a: ");
        }
        deep.push('1');
        for _ in 0..80 {
            deep.push('}');
        }
        deep.push('\n');
        let m = module(&[("vault.cue", deep.as_str())]);
        assert!(matches!(
            evaluate_overlay(&m, &[], &opts()),
            Err(BackendError::Limit(_))
        ));

        // A list comprehension large enough to outlast a 1ms deadline.
        let m = module(&[(
            "vault.cue",
            "package vault\nimport \"list\"\nx: list.Sum([for i in list.Range(0, 2000000, 1) {i}])\n",
        )]);
        let quick = OverlayOptions {
            timeout: Duration::from_millis(1),
            ..opts()
        };
        assert!(matches!(
            evaluate_overlay(&m, &[], &quick),
            Err(BackendError::Limit(_))
        ));
    }

    #[test]
    fn refuses_oversized_sources_before_evaluating() {
        let m = module(&[("vault.cue", "package vault\n")]);
        let items = Zeroizing::new(format!(
            "package vault\nx: \"{}\"\n",
            "x".repeat(MAX_SOURCE_BYTES)
        ));
        assert!(matches!(
            evaluate_overlay(&m, &[("items.cue", &items)], &opts()),
            Err(BackendError::Limit(_))
        ));
    }

    #[test]
    fn refuses_new_evaluations_while_timed_out_ones_still_run() {
        static ABANDONED: AbandonedEvaluations = AbandonedEvaluations::new(1, 2);
        let root = Path::new(OVERLAY_ROOT);
        let slow = module(&[(
            "vault.cue",
            "package vault\nimport \"list\"\nx: list.Sum([for i in list.Range(0, 2000000, 1) {i}])\n",
        )]);
        let quick = OverlayOptions {
            timeout: Duration::from_millis(1),
            ..opts()
        };
        assert!(matches!(
            evaluate_overlay_limited(root, &slow, &[], &quick, &ABANDONED),
            Err(BackendError::Limit(_))
        ));
        assert_eq!(ABANDONED.running(), 1);

        // The timed-out thread still runs, so nothing new is started for
        // the same config, whatever items come with it.
        let items = Zeroizing::new(String::from("package vault\ny: 1\n"));
        assert!(matches!(
            evaluate_overlay_limited(root, &slow, &[("items.cue", &items)], &opts(), &ABANDONED),
            Err(BackendError::Internal(_))
        ));

        // A vault with another config is not held up by it.
        let small = module(&[("vault.cue", "package vault\na: 1\n")]);
        assert_eq!(
            evaluate_overlay_limited(root, &small, &[], &opts(), &ABANDONED).unwrap(),
            serde_json::json!({"a": 1})
        );

        // Once it finishes, its slot is released.
        let started = std::time::Instant::now();
        while ABANDONED.running() > 0 {
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "never finished"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ABANDONED.admit(ABANDONED.module_key(&slow)).is_ok());
    }

    #[test]
    fn caps_timed_out_evaluations_per_module_and_in_total() {
        let abandoned = AbandonedEvaluations::new(2, 3);
        let (first, second, third) = (1, 2, 3);
        abandoned.abandon(first);
        assert!(abandoned.admit(first).is_ok());
        abandoned.abandon(first);
        assert!(abandoned.admit(first).is_err());
        assert!(abandoned.admit(second).is_ok());
        abandoned.abandon(second);
        // The process-wide cap is a backstop over every module.
        assert!(abandoned.admit(third).is_err());
        abandoned.release(first);
        assert!(abandoned.admit(first).is_ok());
        assert!(abandoned.admit(third).is_ok());
        abandoned.release(first);
        abandoned.release(second);
        assert_eq!(abandoned.running(), 0);
        assert!(
            abandoned
                .lock()
                .per_module
                .as_ref()
                .is_none_or(HashMap::is_empty)
        );
    }

    #[test]
    fn measures_source_nesting_through_strings_and_interpolations() {
        assert_eq!(source_nesting_depth("a: {b: [1, (2)]}"), 3);
        assert_eq!(source_nesting_depth("a: \"{{{[[[\" // ((((\n"), 0);
        assert_eq!(source_nesting_depth(r##"a: #"\(x)"#"##), 0);
        assert_eq!(source_nesting_depth(r##"a: #"\#(x)"#"##), 1);
        assert_eq!(source_nesting_depth(r#"a: "\("\([x])")""#), 3);
        assert_eq!(source_nesting_depth("a: '''\n\\({b: 1})\n'''"), 2);
        assert_eq!(source_nesting_depth(r"#D: {x: '\''}"), 1);
        // An unterminated single-line string ends at the newline, as in
        // rscue's lexer, so brackets on the following lines still count.
        assert_eq!(source_nesting_depth("a: \"x\nb: [[[]]]\n"), 3);
        assert_eq!(source_nesting_depth("a: 'x\nb: [[[]]]\n"), 3);
        assert_eq!(source_nesting_depth("a: \"x\\\nb: [[[]]]\n"), 3);
        assert_eq!(source_nesting_depth("a: #\"x\nb: [[[]]]\n"), 3);
        // Multi-line strings still span lines.
        assert_eq!(source_nesting_depth("a: \"\"\"\n[[[\n\"\"\"\n"), 0);
        assert_eq!(
            source_nesting_depth("a: \"\"\"\n[[[\n \t\"\"\"\nb: [[]]\n"),
            2
        );
        // A multi-line string closes only where spaces and tabs alone
        // precede the delimiter on its line, as in rscue's lexer, so a
        // mid-line delimiter cannot shift the string over the code after it.
        for (open, close) in [("\"\"\"", "\"\"\""), ("'''", "'''"), ("#\"\"\"", "\"\"\"#")] {
            let src = format!("a: {open}\n  x {close}\n  {close}\nb: [[[]]]\n");
            assert_eq!(source_nesting_depth(&src), 3, "{src}");
        }
        // Nor right after an interpolation that resumes the string mid-line.
        assert_eq!(
            source_nesting_depth("a: \"\"\"\n\\(1)\"\"\"\n\"\"\"\nb: [[[]]]\n"),
            3
        );
        // An escaped newline starts a line where the delimiter may close.
        assert_eq!(
            source_nesting_depth("a: \"\"\"\n x\\\n\"\"\"\nb: [[[]]]\n"),
            3
        );
        // Opening quotes not followed by a newline end the string at once.
        assert_eq!(source_nesting_depth("a: \"\"\" [[[]]]\n"), 3);
        assert_eq!(
            source_nesting_depth("a: #\"\"\"# + \"\" + #\"\"# + [[[]]]\n"),
            3
        );
    }

    #[test]
    fn refuses_nesting_that_would_overflow_the_parser() {
        // Without the pre-scan, 100k nested lists overflow rscue's parser
        // stack and abort the process.
        for src in [
            format!(
                "package vault\nd: {}{}\n",
                "[".repeat(100_000),
                "]".repeat(100_000)
            ),
            format!(
                "package vault\nd: {}1{}\n",
                "{a: ".repeat(300),
                "}".repeat(300)
            ),
            format!(
                "package vault\nd: \"{}x{}\"\n",
                "\\(\"".repeat(300),
                "\")".repeat(300)
            ),
            // A mid-line delimiter must not end a multi-line string early
            // and open another that hides the nesting after it.
            format!(
                "package vault\na: \"\"\"\n  x \"\"\"\n  \"\"\"\nd: {}{}\n",
                "[".repeat(100_000),
                "]".repeat(100_000)
            ),
            // An unterminated string must not hide the nesting after it.
            format!(
                "package vault\na: \"x\nd: {}{}\n",
                "[".repeat(100_000),
                "]".repeat(100_000)
            ),
        ] {
            let m = module(&[("vault.cue", src.as_str())]);
            assert!(
                matches!(
                    evaluate_overlay(&m, &[], &opts()),
                    Err(BackendError::Limit(_))
                ),
                "{}",
                &src[..40]
            );
        }
        // Deep values built by reference, not syntax, stop at the JSON depth.
        let mut src = String::from("package vault\n_x0: 1\n");
        for i in 1..2000 {
            let _ =
                std::fmt::Write::write_fmt(&mut src, format_args!("_x{i}: {{a: _x{}}}\n", i - 1));
        }
        src.push_str("out: _x1999\n");
        let m = module(&[("vault.cue", src.as_str())]);
        assert!(matches!(
            evaluate_overlay(&m, &[], &opts()),
            Err(BackendError::Limit(_))
        ));
    }

    #[test]
    fn incomplete_values_export_as_null() {
        let m = module(&[("vault.cue", "package vault\na: string\nb: \"x\"\n")]);
        let out = evaluate_overlay(&m, &[], &opts()).unwrap();
        assert_eq!(out, serde_json::json!({"a": null, "b": "x"}));
    }
}
