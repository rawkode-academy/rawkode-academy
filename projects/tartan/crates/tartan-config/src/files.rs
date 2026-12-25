//! Reading a configuration package and what it needs from a repository at one commit.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use async_trait::async_trait;
use regex::Regex;
use sha2::{Digest as _, Sha256};

use crate::ConfigError;

/// Restores generated CUE provider schemas matching a repository's `cuenv.lock`.
pub trait ProviderSchemaCache: Send + Sync {
    /// Populates any missing generated `cue.mod/gen/.../*.cue` files into `files`.
    fn sync(&self, files: &mut BTreeMap<String, String>) -> anyhow::Result<()>;
}

/// A [`ProviderSchemaCache`] backed by a trusted directory on disk.
#[derive(Clone, Debug)]
pub struct DirProviderSchemaCache(pub PathBuf);

impl ProviderSchemaCache for DirProviderSchemaCache {
    fn sync(&self, files: &mut BTreeMap<String, String>) -> anyhow::Result<()> {
        crate::providers::sync(files, &self.0)
    }
}

/// A [`ProviderSchemaCache`] reading `TARTAN_CUENV_CACHE` from the process environment.
#[derive(Clone, Copy, Debug, Default)]
pub struct EnvProviderSchemaCache;

impl ProviderSchemaCache for EnvProviderSchemaCache {
    fn sync(&self, files: &mut BTreeMap<String, String>) -> anyhow::Result<()> {
        if let Some(cache) = std::env::var_os("TARTAN_CUENV_CACHE") {
            crate::providers::sync(files, std::path::Path::new(&cache))?;
        }
        Ok(())
    }
}

/// A no-op [`ProviderSchemaCache`] that restores no generated provider schemas.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopProviderSchemaCache;

impl ProviderSchemaCache for NoopProviderSchemaCache {
    fn sync(&self, _files: &mut BTreeMap<String, String>) -> anyhow::Result<()> {
        Ok(())
    }
}

/// A directory entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// The entry's name.
    pub name: String,
    /// Whether it is a directory.
    pub is_dir: bool,
}

/// A repository at one commit, as the loader reads it. Paths are relative to the root, with
/// `/` separators; the root is `""`.
#[async_trait]
pub trait ConfigSource: Send + Sync {
    /// The entries of directory `dir`, or `None` if there is no such directory.
    async fn list(&self, dir: &str) -> anyhow::Result<Option<Vec<DirEntry>>>;

    /// The contents of file `path`, or `None` if there is no such file.
    async fn read(&self, path: &str) -> anyhow::Result<Option<Vec<u8>>>;
}

/// How much a configuration may read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Files read.
    pub files: usize,
    /// Directories listed.
    pub dirs: usize,
    /// Bytes of CUE read.
    pub bytes: usize,
}

/// The limits [`load`] applies.
pub const LIMITS: Limits = Limits {
    files: 500,
    dirs: 64,
    bytes: 4 << 20,
};

/// The files of a configuration: path to contents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigFiles {
    // Share generated provider schemas across all project evaluations at this commit.
    files: std::sync::Arc<BTreeMap<String, String>>,
}

impl ConfigFiles {
    /// Each file and its contents, by path.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &String)> {
        self.files.iter()
    }

    /// The contents of the file at `path`.
    pub fn get(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(String::as_str)
    }

    /// Whether there is a file at `path`.
    pub fn contains(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// The directories (`""` for the root) holding a `*.cue` file that declares
    /// `package <name>`, outside `cue.mod/`.
    pub fn package_dirs(&self, name: &str) -> BTreeSet<String> {
        self.files
            .iter()
            .filter(|(path, _)| path.ends_with(".cue") && !path.starts_with("cue.mod/"))
            .filter(|(_, contents)| package_of(contents).as_deref() == Some(name))
            .map(|(path, _)| path.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned())
            .collect()
    }

    /// The module path `cue.mod/module.cue` declares, without a major version suffix.
    pub fn module_path(&self) -> Option<String> {
        self.files
            .get("cue.mod/module.cue")
            .and_then(|text| module_of(text))
    }

    /// A deterministic SHA-256 digest of the file paths and contents plus file count: two sets of
    /// files with the same digest evaluate the same, stably across restarts and Rust versions.
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        for (path, contents) in self.files.iter() {
            hasher.update((path.len() as u64).to_be_bytes());
            hasher.update(path.as_bytes());
            hasher.update((contents.len() as u64).to_be_bytes());
            hasher.update(contents.as_bytes());
        }
        format!("{}-{}", hex::encode(hasher.finalize()), self.files.len())
    }

    /// Whether a root file declares `package <name>`.
    pub fn has_root_package(&self, name: &str) -> bool {
        self.files
            .iter()
            .filter(|(path, _)| !path.contains('/'))
            .any(|(_, contents)| package_of(contents).as_deref() == Some(name))
    }
}

impl FromIterator<(String, String)> for ConfigFiles {
    fn from_iter<I: IntoIterator<Item = (String, String)>>(files: I) -> Self {
        Self {
            files: std::sync::Arc::new(files.into_iter().collect()),
        }
    }
}

/// Reads the root's `*.cue` files, the repository's `cue.mod/`, the directories of the
/// module's packages that those files import (transitively), and the files they embed with
/// `@embed(file=...)` or `@embed(glob=...)`, within `limits`. Embedded files must be UTF-8 text
/// (JSON, YAML, text), the formats a configuration embeds.
pub async fn load(source: &dyn ConfigSource, limits: Limits) -> Result<ConfigFiles, ConfigError> {
    let mut loader = Loader {
        source,
        limits,
        files: BTreeMap::new(),
        dirs: 0,
        bytes: 0,
    };
    let Some(root) = loader.list("").await? else {
        return Ok(ConfigFiles::default());
    };
    loader.read_cue_files("", &root).await?;
    if root
        .iter()
        .any(|entry| entry.is_dir && entry.name == "cue.mod")
    {
        loader.read_tree("cue.mod").await?;
    }
    let module = loader
        .files
        .get("cue.mod/module.cue")
        .and_then(|text| module_of(text));

    if let Some(module) = module {
        let mut visited: BTreeSet<String> = BTreeSet::from([String::new()]);
        let mut pending: VecDeque<String> = loader.imported_dirs(&module, &visited);
        while let Some(dir) = pending.pop_front() {
            if !visited.insert(dir.clone()) {
                continue;
            }
            if let Some(entries) = loader.list(&dir).await? {
                loader.read_cue_files(&dir, &entries).await?;
            }
            pending.extend(loader.imported_dirs(&module, &visited));
        }
    }
    loader.read_embedded().await?;
    Ok(ConfigFiles {
        files: loader.files.into(),
    })
}

/// The limits [`load_tree`] applies: a whole module's CUE, as project discovery reads it.
pub const TREE_LIMITS: Limits = Limits {
    files: 4000,
    dirs: 2000,
    bytes: 32 << 20,
};

/// Discovery reads the root cuenv.lock and `*.cue` files outside directories CUE's `./...`
/// skips (names starting with `.` or `_`, `testdata`) and `node_modules`, or anything under the
/// root's `cue.mod/` that is CUE.
pub fn tree_wants(path: &str) -> bool {
    if path == "cuenv.lock" {
        return true;
    }
    if !path.ends_with(".cue") {
        return false;
    }
    if path.starts_with("cue.mod/") {
        return true;
    }
    let mut dirs: Vec<&str> = path.split('/').collect();
    dirs.pop();
    !dirs.iter().any(|dir| {
        dir.starts_with('.')
            || dir.starts_with('_')
            || *dir == "testdata"
            || *dir == "node_modules"
            || *dir == "cue.mod"
    })
}

/// Every CUE file of a module at one commit, `cue` (path to contents, as [`tree_wants`] picks
/// them), and the files they embed, read from `source`, within `limits`. Restores generated
/// provider schemas via [`EnvProviderSchemaCache`].
pub async fn load_tree(
    source: &dyn ConfigSource,
    cue: BTreeMap<String, String>,
    limits: Limits,
) -> Result<ConfigFiles, ConfigError> {
    let cache: Arc<dyn ProviderSchemaCache> = Arc::new(EnvProviderSchemaCache);
    load_tree_with_cache(source, cue, limits, cache).await
}

/// Like [`load_tree`], using an explicit [`ProviderSchemaCache`] instead of reading the process
/// environment directly.
pub async fn load_tree_with_cache(
    source: &dyn ConfigSource,
    cue: BTreeMap<String, String>,
    limits: Limits,
    cache: Arc<dyn ProviderSchemaCache>,
) -> Result<ConfigFiles, ConfigError> {
    // Count everything supplied by Git, including committed files under
    // cue.mod/gen and embeds, before adding anything from the image.
    if cue.len() > limits.files {
        return Err(too_large(format!("{} files", limits.files)));
    }
    let bytes: usize = cue.values().map(String::len).sum();
    if bytes > limits.bytes {
        return Err(too_large(format!("{} bytes of CUE", limits.bytes)));
    }
    let mut loader = Loader {
        source,
        limits,
        files: cue,
        dirs: 0,
        bytes,
    };
    loader.read_embedded().await?;
    let mut files = loader.files;
    if files.contains_key("cuenv.lock") {
        files = tartan_telemetry::spawn_blocking_instrumented(move || {
            let original = files.len();
            cache.sync(&mut files)?;
            // Apply the same ceiling to injected caches. The directory
            // implementation additionally checks before reading each file.
            let added = files.len().saturating_sub(original);
            let bytes = files
                .values()
                .map(String::len)
                .sum::<usize>()
                .saturating_sub(loader.bytes);
            crate::providers::check_budget(added, bytes as u64)?;
            Ok::<_, anyhow::Error>(files)
        })
        .await
        .map_err(|error| ConfigError::Evaluator(error.to_string()))?
        .map_err(|error| ConfigError::Evaluator(error.to_string()))?;
    }
    Ok(ConfigFiles {
        files: files.into(),
    })
}

struct Loader<'a> {
    source: &'a dyn ConfigSource,
    limits: Limits,
    files: BTreeMap<String, String>,
    dirs: usize,
    bytes: usize,
}

impl Loader<'_> {
    async fn list(&mut self, dir: &str) -> Result<Option<Vec<DirEntry>>, ConfigError> {
        self.dirs += 1;
        if self.dirs > self.limits.dirs {
            return Err(too_large(format!("{} directories", self.limits.dirs)));
        }
        self.source
            .list(dir)
            .await
            .map_err(|error| ConfigError::Evaluator(format!("{error:#}")))
    }

    async fn read(&mut self, path: String) -> Result<(), ConfigError> {
        if self.files.len() >= self.limits.files {
            return Err(too_large(format!("{} files", self.limits.files)));
        }
        // A file that is missing is left out, so the evaluator reports it as `cue` would.
        let Some(bytes) = self
            .source
            .read(&path)
            .await
            .map_err(|error| ConfigError::Evaluator(format!("{error:#}")))?
        else {
            return Ok(());
        };
        self.bytes += bytes.len();
        if self.bytes > self.limits.bytes {
            return Err(too_large(format!("{} bytes of CUE", self.limits.bytes)));
        }
        let text = String::from_utf8(bytes)
            .map_err(|_| ConfigError::Invalid(format!("{path} is not UTF-8")))?;
        self.files.insert(path, text);
        Ok(())
    }

    async fn read_cue_files(&mut self, dir: &str, entries: &[DirEntry]) -> Result<(), ConfigError> {
        for entry in entries {
            if !entry.is_dir && entry.name.ends_with(".cue") {
                self.read(join(dir, &entry.name)).await?;
            }
        }
        Ok(())
    }

    /// Every file under `dir`, recursively.
    async fn read_tree(&mut self, dir: &str) -> Result<(), ConfigError> {
        let mut pending = VecDeque::from([dir.to_owned()]);
        while let Some(dir) = pending.pop_front() {
            let Some(entries) = self.list(&dir).await? else {
                continue;
            };
            for entry in entries {
                let path = join(&dir, &entry.name);
                if entry.is_dir {
                    pending.push_back(path);
                } else if entry.name.ends_with(".cue") {
                    self.read(path).await?;
                }
            }
        }
        Ok(())
    }

    /// Reads the files that loaded package files embed. Paths are relative to the embedding
    /// file's directory; one that leaves the repository is skipped, for the evaluator to refuse.
    async fn read_embedded(&mut self) -> Result<(), ConfigError> {
        let mut wanted: BTreeSet<Embed> = BTreeSet::new();
        for (path, text) in &self.files {
            if path.starts_with("cue.mod/") || !path.ends_with(".cue") {
                continue;
            }
            let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            for embed in embeds_of(text) {
                let (pattern, glob) = match &embed {
                    Embed::File(p) => (p.as_str(), false),
                    Embed::Glob(p) => (p.as_str(), true),
                };
                if let Some(resolved) = resolve(dir, pattern) {
                    wanted.insert(if glob {
                        Embed::Glob(resolved)
                    } else {
                        Embed::File(resolved)
                    });
                }
            }
        }
        for embed in wanted {
            match embed {
                Embed::File(path) => {
                    if !self.files.contains_key(&path) {
                        self.read(path).await?;
                    }
                }
                Embed::Glob(pattern) => {
                    for path in self.glob(&pattern).await? {
                        if !self.files.contains_key(&path) {
                            self.read(path).await?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The files matching `pattern`, a `/`-separated glob relative to the root whose elements
    /// may use `*`, `?` and `[...]`.
    async fn glob(&mut self, pattern: &str) -> Result<Vec<String>, ConfigError> {
        let elements: Vec<&str> = pattern.split('/').collect();
        let mut dirs = vec![String::new()];
        let mut found = Vec::new();
        for (index, element) in elements.iter().enumerate() {
            let last = index + 1 == elements.len();
            let matcher = glob::Pattern::new(element).ok();
            let mut next = Vec::new();
            for dir in &dirs {
                let Some(entries) = self.list(dir).await? else {
                    continue;
                };
                for entry in entries {
                    let matches = match &matcher {
                        Some(matcher) => matcher.matches(&entry.name),
                        None => entry.name == *element,
                    };
                    if !matches {
                        continue;
                    }
                    let path = join(dir, &entry.name);
                    match (last, entry.is_dir) {
                        (true, false) => found.push(path),
                        (false, true) => next.push(path),
                        _ => {}
                    }
                }
            }
            dirs = next;
        }
        Ok(found)
    }

    /// The module's directories that loaded files import and that are not `visited`.
    fn imported_dirs(&self, module: &str, visited: &BTreeSet<String>) -> VecDeque<String> {
        let prefix = format!("{module}/");
        let mut dirs: BTreeSet<String> = BTreeSet::new();
        for (path, text) in &self.files {
            if path.starts_with("cue.mod/") {
                continue;
            }
            for import in imports_of(text) {
                if let Some(dir) = import.strip_prefix(&prefix)
                    && !visited.contains(dir)
                {
                    dirs.insert(dir.to_owned());
                }
            }
        }
        dirs.into_iter().collect()
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn too_large(limit: String) -> ConfigError {
    ConfigError::Invalid(format!("the configuration needs more than {limit}"))
}

static PACKAGE_CLAUSE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^package\s+([A-Za-z_][A-Za-z0-9_]*)").expect("valid regex"));
static MODULE_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?m)^\s*module:\s*"([^"@]+)"#).expect("valid regex"));
static SINGLE_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^\s*import\s+(?:[A-Za-z_][A-Za-z0-9_]*\s+)?"([^"]+)""#).expect("valid regex")
});
static IMPORT_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?ms)^\s*import\s*\((.*?)\)").expect("valid regex"));
static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]+)""#).expect("valid regex"));

/// The package a CUE file declares: the first clause that is not a comment or an attribute.
/// `text` with its package clause naming `name` instead.
pub(crate) fn rename_package(text: &str, name: &str) -> String {
    let mut done = false;
    text.lines()
        .map(|line| {
            let trimmed = line.trim();
            if done
                || trimmed.is_empty()
                || trimmed.starts_with("//")
                || trimmed.starts_with('@')
                || !PACKAGE_CLAUSE.is_match(trimmed)
            {
                return line.to_owned();
            }
            done = true;
            PACKAGE_CLAUSE
                .replace(trimmed, format!("package {name}"))
                .into_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

pub(crate) fn package_of(text: &str) -> Option<String> {
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("//") || line.starts_with('@') {
            continue;
        }
        return PACKAGE_CLAUSE
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_owned());
    }
    None
}

/// The module path `cue.mod/module.cue` declares, without a major version suffix.
fn module_of(text: &str) -> Option<String> {
    MODULE_FIELD
        .captures(text)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
}

static EMBED_ATTRIBUTE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@embed\(([^)]*)\)").expect("valid regex"));
static EMBED_ARGUMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b(file|glob)\s*=\s*(?:"([^"]*)"|([^,\s)]+))"#).expect("valid regex")
});

/// What an `@embed` attribute names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Embed {
    File(String),
    Glob(String),
}

/// Strips CUE `//` line comments while preserving string literals (`"..."`, `'...'`, `"""..."""`,
/// `'''...'''`, and raw `#"..."#`) so commented-out `@embed` attributes or `import` clauses are
/// ignored.
fn strip_line_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        // Line comment outside any string literal.
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Raw string prefix: one or more `#` immediately followed by `"` or `'`.
        if bytes[i] == b'#' {
            let mut hashes = 0;
            while i + hashes < bytes.len() && bytes[i + hashes] == b'#' {
                hashes += 1;
            }
            if i + hashes < bytes.len() && matches!(bytes[i + hashes], b'"' | b'\'') {
                let quote = bytes[i + hashes];
                let triple = i + hashes + 2 < bytes.len()
                    && bytes[i + hashes + 1] == quote
                    && bytes[i + hashes + 2] == quote;
                let delim_len = if triple { 3 } else { 1 };
                let start = i;
                i += hashes + delim_len;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && i + hashes + 1 < bytes.len() {
                        // Raw escape is `\#...<char>`; skip past the hashes and escaped char.
                        let is_raw_esc = (1..=hashes).all(|k| bytes[i + k] == b'#');
                        if is_raw_esc {
                            i += hashes + 2;
                            continue;
                        }
                    }
                    let quotes_match = i + delim_len + hashes <= bytes.len()
                        && (0..delim_len).all(|k| bytes[i + k] == quote)
                        && (0..hashes).all(|k| bytes[i + delim_len + k] == b'#');
                    if quotes_match {
                        i += delim_len + hashes;
                        break;
                    }
                    i += 1;
                }
                out.push_str(&text[start..i]);
                continue;
            }
        }
        // Normal or multiline string/bytes literal.
        if matches!(bytes[i], b'"' | b'\'') {
            let quote = bytes[i];
            let triple = i + 2 < bytes.len() && bytes[i + 1] == quote && bytes[i + 2] == quote;
            let delim_len = if triple { 3 } else { 1 };
            let start = i;
            i += delim_len;
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 2;
                    continue;
                }
                if i + delim_len <= bytes.len() && (0..delim_len).all(|k| bytes[i + k] == quote) {
                    i += delim_len;
                    break;
                }
                i += 1;
            }
            out.push_str(&text[start..i]);
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or('\0');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// The files and globs a CUE file's `@embed` attributes name, relative to its directory.
fn embeds_of(text: &str) -> Vec<Embed> {
    let stripped = strip_line_comments(text);
    EMBED_ATTRIBUTE
        .captures_iter(&stripped)
        .filter_map(|c| c.get(1))
        .flat_map(|args| EMBED_ARGUMENT.captures_iter(args.as_str()))
        .filter_map(|c| {
            let value = c.get(2).or_else(|| c.get(3))?.as_str().to_owned();
            Some(match c.get(1)?.as_str() {
                "file" => Embed::File(value),
                _ => Embed::Glob(value),
            })
        })
        .collect()
}

/// `path` relative to directory `dir`, as a path from the root; `None` when it is absolute or
/// leaves the root.
fn resolve(dir: &str, path: &str) -> Option<String> {
    if path.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The import paths in a CUE file, without `:package` qualifiers.
fn imports_of(text: &str) -> Vec<String> {
    let stripped = strip_line_comments(text);
    let mut paths: Vec<String> = SINGLE_IMPORT
        .captures_iter(&stripped)
        .filter_map(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
        .collect();
    for block in IMPORT_BLOCK
        .captures_iter(&stripped)
        .filter_map(|c| c.get(1))
    {
        paths.extend(
            QUOTED
                .captures_iter(block.as_str())
                .filter_map(|c| c.get(1))
                .map(|m| m.as_str().to_owned()),
        );
    }
    paths
        .into_iter()
        .map(|path| path.split(':').next().unwrap_or_default().to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// A repository in memory.
    struct Memory {
        files: BTreeMap<String, String>,
        reads: Mutex<Vec<String>>,
    }

    impl Memory {
        fn new(files: &[(&str, &str)]) -> Self {
            Self {
                files: files
                    .iter()
                    .map(|(p, c)| ((*p).to_owned(), (*c).to_owned()))
                    .collect(),
                reads: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl ConfigSource for Memory {
        async fn list(&self, dir: &str) -> anyhow::Result<Option<Vec<DirEntry>>> {
            let prefix = if dir.is_empty() {
                String::new()
            } else {
                format!("{dir}/")
            };
            let mut entries: BTreeMap<String, bool> = BTreeMap::new();
            for path in self.files.keys() {
                if let Some(rest) = path.strip_prefix(&prefix) {
                    match rest.split_once('/') {
                        Some((name, _)) => entries.insert(name.to_owned(), true),
                        None => entries.insert(rest.to_owned(), false),
                    };
                }
            }
            Ok((!entries.is_empty()).then(|| {
                entries
                    .into_iter()
                    .map(|(name, is_dir)| DirEntry { name, is_dir })
                    .collect()
            }))
        }

        async fn read(&self, path: &str) -> anyhow::Result<Option<Vec<u8>>> {
            self.reads
                .lock()
                .expect("never poisoned")
                .push(path.to_owned());
            Ok(self.files.get(path).map(|c| c.clone().into_bytes()))
        }
    }

    fn paths(files: &ConfigFiles) -> Vec<&str> {
        files.iter().map(|(p, _)| p.as_str()).collect()
    }

    #[tokio::test]
    async fn loads_the_root_the_module_and_what_is_imported() {
        let repo = Memory::new(&[
            ("cue.mod/module.cue", "module: \"example.com/acme@v0\"\n"),
            ("cue.mod/pkg/x/x.cue", "package x\n"),
            (
                "tartan.cue",
                "package tartan\nimport \"example.com/acme/config/fields\"\n",
            ),
            ("env.cue", "package cuenv\n"),
            ("README.md", "not cue"),
            (
                "config/fields/fields.cue",
                "package fields\nimport (\n\tb \"example.com/acme/config/base:base\"\n\t\"strings\"\n)\n",
            ),
            ("config/base/base.cue", "package base\n"),
            ("unrelated/other.cue", "package other\n"),
        ]);
        let files = load(&repo, LIMITS).await.expect("loads");
        assert_eq!(
            paths(&files),
            vec![
                "config/base/base.cue",
                "config/fields/fields.cue",
                "cue.mod/module.cue",
                "cue.mod/pkg/x/x.cue",
                "env.cue",
                "tartan.cue",
            ]
        );
        assert!(files.has_root_package("tartan"));
        assert!(
            !repo
                .reads
                .lock()
                .expect("never poisoned")
                .contains(&"unrelated/other.cue".to_owned())
        );
    }

    #[tokio::test]
    async fn loads_embedded_files() {
        let repo = Memory::new(&[
            ("cue.mod/module.cue", "module: \"example.com/acme@v0\"\n"),
            (
                "tartan.cue",
                "@extern(embed)\npackage tartan\na: _ @embed(file=\"config/a.json\")\nb: _ @embed(glob=config/*.yaml, type=yaml)\nc: _ @embed(file=\"../outside.json\")\nd: _ @embed(file=missing.json)\n",
            ),
            ("config/a.json", "{}"),
            ("config/b.yaml", "b: 1\n"),
            ("config/c.yaml", "c: 1\n"),
            ("config/nested/d.yaml", "d: 1\n"),
            ("config/e.json", "{}"),
        ]);
        let files = load(&repo, LIMITS).await.expect("loads");
        assert_eq!(
            paths(&files),
            vec![
                "config/a.json",
                "config/b.yaml",
                "config/c.yaml",
                "cue.mod/module.cue",
                "tartan.cue",
            ]
        );
        assert_eq!(resolve("config", "../a.json").as_deref(), Some("a.json"));
        assert_eq!(resolve("", "../a.json"), None);
        assert_eq!(resolve("", "/etc/passwd"), None);
    }

    #[tokio::test]
    async fn an_empty_repository_has_no_configuration() {
        let files = load(&Memory::new(&[]), LIMITS).await.expect("loads");
        assert!(!files.has_root_package("tartan"));
    }

    #[tokio::test]
    async fn limits_are_enforced() {
        let repo = Memory::new(&[
            ("a.cue", "package tartan\n"),
            ("b.cue", "package tartan\n"),
            ("c.cue", "package tartan\n"),
        ]);
        let few_files = Limits { files: 2, ..LIMITS };
        assert!(load(&repo, few_files).await.is_err());
        let few_bytes = Limits {
            bytes: 20,
            ..LIMITS
        };
        assert!(load(&repo, few_bytes).await.is_err());
        let no_dirs = Limits { dirs: 0, ..LIMITS };
        assert!(load(&repo, no_dirs).await.is_err());
        assert!(load(&repo, LIMITS).await.is_ok());
    }

    #[test]
    fn finds_packages_and_imports() {
        assert_eq!(
            package_of("// c\n@if(x)\npackage tartan\n").as_deref(),
            Some("tartan")
        );
        assert_eq!(package_of("a: 1\n"), None);
        assert_eq!(
            imports_of("import \"a/b\"\nimport x \"c/d:e\"\nimport (\n\t\"f\"\n\ty \"g/h\"\n)\n"),
            vec!["a/b", "c/d", "f", "g/h"]
        );
        assert_eq!(
            module_of("module: \"example.com/acme@v0\"\n").as_deref(),
            Some("example.com/acme")
        );
    }

    #[test]
    fn embeds_and_imports_skip_line_comments() {
        let cue = r#"
package tartan
// import "example.com/acme/commented"
import (
    // "example.com/acme/also-commented"
    "example.com/acme/real"
)
// x: _ @embed(file="secret.json")
y: _ @embed(file="real.json") // @embed(glob="*.secret")
url: "https://example.com//not-a-comment"
"#;
        assert_eq!(imports_of(cue), vec!["example.com/acme/real"]);
        assert_eq!(embeds_of(cue), vec![Embed::File("real.json".to_owned())]);
    }

    #[test]
    fn digest_is_deterministic_sha256_and_boundary_safe() {
        let a = ConfigFiles::from_iter([("a".into(), "bc".into())]);
        let b = ConfigFiles::from_iter([("ab".into(), "c".into())]);
        let a_again = ConfigFiles::from_iter([("a".into(), "bc".into())]);
        assert_eq!(a.digest(), a_again.digest());
        assert_ne!(a.digest(), b.digest());
        // 64 lowercase hex chars + "-" + count.
        let digest = a.digest();
        let (hex_part, count_part) = digest.split_once('-').expect("dash");
        assert_eq!(hex_part.len(), 64);
        assert!(hex_part.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(count_part, "1");
    }

    struct Generated(usize);

    impl ProviderSchemaCache for Generated {
        fn sync(&self, files: &mut BTreeMap<String, String>) -> anyhow::Result<()> {
            for n in 0..self.0 {
                files
                    .entry(format!("cue.mod/gen/example/{n}.cue"))
                    .or_insert_with(|| "package provider".into());
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn discovery_budgets_git_and_generated_files_separately() {
        let repo = Memory::new(&[("extra.json", "{}")]);
        let cue = BTreeMap::from([
            ("cuenv.lock".to_string(), String::new()),
            (
                "main.cue".to_string(),
                "package x\na: _ @embed(file=extra.json)\n".to_string(),
            ),
            ("cue.mod/gen/example/0.cue".to_string(), "committed".into()),
        ]);
        let limits = Limits {
            files: 4,
            bytes: 64,
            ..TREE_LIMITS
        };
        let cache = Arc::new(Generated(TREE_LIMITS.files + 2));
        let tree = load_tree_with_cache(&repo, cue.clone(), limits, cache.clone())
            .await
            .expect("separate budgets");
        assert_eq!(tree.iter().count(), TREE_LIMITS.files + 5);
        assert!(tree.contains("extra.json"));
        assert_eq!(tree.files["cue.mod/gen/example/0.cue"], "committed");
        for reduced in [
            Limits { files: 3, ..limits },
            Limits {
                bytes: 10,
                ..limits
            },
        ] {
            assert!(
                load_tree_with_cache(&repo, cue.clone(), reduced, cache.clone())
                    .await
                    .is_err()
            );
        }
        let error = load_tree_with_cache(
            &repo,
            cue,
            limits,
            Arc::new(Generated(crate::providers::MAX_FILES + 2)),
        )
        .await
        .expect_err("provider cap");
        assert!(error.to_string().contains("provider schemas"));
    }

    #[tokio::test]
    async fn committed_generated_paths_still_count_as_repository_files() {
        let cue = (0..=TREE_LIMITS.files)
            .map(|n| (format!("cue.mod/gen/untrusted/{n}.cue"), String::new()))
            .collect();
        let error =
            load_tree_with_cache(&Memory::new(&[]), cue, TREE_LIMITS, Arc::new(Generated(0)))
                .await
                .expect_err("repository limit");
        assert!(error.to_string().contains("4000 files"));
    }

    #[tokio::test]
    async fn load_tree_with_cache_uses_injected_provider_cache() {
        struct FakeCache;
        impl ProviderSchemaCache for FakeCache {
            fn sync(&self, files: &mut BTreeMap<String, String>) -> anyhow::Result<()> {
                files.insert(
                    "cue.mod/gen/example/provider.cue".to_owned(),
                    "package provider\n".to_owned(),
                );
                Ok(())
            }
        }
        let repo = Memory::new(&[]);
        let cue = BTreeMap::from([("cuenv.lock".to_owned(), String::new())]);
        let files = load_tree_with_cache(&repo, cue, TREE_LIMITS, Arc::new(FakeCache))
            .await
            .expect("loads");
        assert!(files.contains("cue.mod/gen/example/provider.cue"));
    }
}
