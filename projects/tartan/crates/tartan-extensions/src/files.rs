//! The files an extension keeps in the forge's bucket: a manifest's `files`.
//!
//! The extension declares the addresses and the host does everything with bytes: it checks who is
//! asking, streams uploads to the bucket, hashes them and answers downloads. Objects are named by
//! their own digest, so nobody can replace one. Documents are small texts about an object: the
//! extension's tool reads each one before it is stored, with what the host measured of the object.
//!
//! ```json
//! "files": {
//!     "prefix": "nix",
//!     "key": "public-key",
//!     "fallback": "https://cache.nixos.org",
//!     "allow": ["push"],
//!     "builds": "push.branches",
//!     "static": {"nix-cache-info": {"content_type": "text/plain", "body": "StoreDir: /nix/store\n"}},
//!     "objects": [{"path": "nar/{sha256.nix32}.nar.zst", "unpack": "zstd",
//!                  "content_type": "application/zstd", "max_bytes": 1000, "max_unpacked_bytes": 9000}],
//!     "documents": [{"path": "{name}.narinfo", "content_type": "text/x-nix-narinfo",
//!                    "max_bytes": 65536, "object": "(?m)^URL: (\\S+)$", "tool": "describe"}]
//! }
//! ```

mod cache;
pub use cache::{CacheEntry, CacheRoutes, MAX_CACHE_BYTES};

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The largest object an extension may declare.
pub const MAX_OBJECT_BYTES: u64 = 10 * 1024 * 1024 * 1024;
/// The most an object may unpack to.
pub const MAX_UNPACKED_BYTES: u64 = 64 * 1024 * 1024 * 1024;
/// The largest document an extension may declare.
pub const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
/// The longest `{name}` in a document's address.
const MAX_NAME_LEN: usize = 128;
/// Nix's base 32 alphabet: no `e`, `o`, `t` or `u`.
const NIX32: &[u8; 32] = b"0123456789abcdfghijklmnpqrsvwxyz";
/// Prefixes the gateway answers itself.
const RESERVED: [&str; 6] = ["api", "auth", "ci", "design", "health", "hooks"];

/// A manifest's `files`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Files {
    /// The word its addresses start with: `/-/<prefix>/<repository>/…`.
    pub prefix: String,
    /// Volatile, job-written data with a shared capacity. Exclusive of permanent routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheRoutes>,
    /// The address of the installation's public key, for an extension whose documents are signed.
    #[serde(default)]
    pub key: Option<String>,
    /// Where a client is sent for an object or document that isn't here.
    #[serde(default)]
    pub fallback: Option<String>,
    /// Permissions of the extension's own that allow storing files, besides pushing to Git.
    #[serde(default)]
    pub allow: Vec<String>,
    /// The setting that lists the branches whose builds may store files, such as `push.branches`.
    /// Without it no build may.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builds: Option<String>,
    /// Fixed texts, by address.
    #[serde(default, rename = "static")]
    pub fixed: BTreeMap<String, FixedFile>,
    /// Files named by their digest.
    #[serde(default)]
    pub objects: Vec<ObjectRoute>,
    /// Small texts that describe an object.
    #[serde(default)]
    pub documents: Vec<DocumentRoute>,
}

/// A text that is the same for every installation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixedFile {
    /// Its media type.
    pub content_type: String,
    /// The text.
    pub body: String,
}

/// Files named by their digest, such as `nar/{sha256.nix32}.nar.zst`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectRoute {
    /// The address, with one `{sha256.nix32}` or `{sha256.hex}`.
    pub path: String,
    /// The media type.
    pub content_type: String,
    /// How the host unpacks it to measure the content.
    #[serde(default)]
    pub unpack: Unpack,
    /// The largest one accepted.
    pub max_bytes: u64,
    /// The most one may unpack to.
    pub max_unpacked_bytes: u64,
}

/// Small texts named by the client, such as `{name}.narinfo`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentRoute {
    /// The address, with one `{name}`: letters, digits, `-` and `_`.
    pub path: String,
    /// The media type.
    pub content_type: String,
    /// The largest one accepted.
    pub max_bytes: usize,
    /// A regular expression whose first group is the address of the object a document is about.
    pub object: String,
    /// The `read` tool that checks a document and writes the one to store.
    pub tool: String,
}

/// How an object is packed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unpack {
    /// It isn't: the object is its own content.
    #[default]
    None,
    /// xz.
    Xz,
    /// Zstandard.
    Zstd,
}

/// What an address is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address<'a> {
    /// One volatile cache object or record.
    Cache(CacheEntry),
    /// The installation's public key.
    Key,
    /// A fixed text.
    Fixed(&'a FixedFile),
    /// An object, which must have this SHA-256.
    Object(&'a ObjectRoute, [u8; 32]),
    /// A document, by its name.
    Document(&'a DocumentRoute, &'a str),
}

impl Files {
    /// What `path`, below the repository's address, is.
    pub fn find<'a>(&'a self, path: &'a str) -> Option<Address<'a>> {
        if let Some(cache) = &self.cache {
            return cache.find(path);
        }
        if self.key.as_deref() == Some(path) {
            return Some(Address::Key);
        }
        if let Some(fixed) = self.fixed.get(path) {
            return Some(Address::Fixed(fixed));
        }
        for route in &self.objects {
            let found = Pattern::parse(&route.path)
                .ok()
                .and_then(|pattern| pattern.digest(path));
            if let Some(digest) = found {
                return Some(Address::Object(route, digest));
            }
        }
        self.documents.iter().find_map(|route| {
            let name = Pattern::parse(&route.path).ok()?.name(path)?;
            Some(Address::Document(route, name))
        })
    }

    /// Checks the declaration; `tools` are the package's `read` tools.
    pub(crate) fn check(
        &self,
        access: &BTreeSet<&str>,
        tools: &BTreeSet<&str>,
    ) -> Result<(), String> {
        if !tartan_config::access::valid_name(&self.prefix)
            || RESERVED.contains(&self.prefix.as_str())
        {
            return Err(format!(
                "files.prefix {:?} is not a free name (lower case letters, digits and -)",
                self.prefix
            ));
        }
        if let Some(cache) = &self.cache {
            cache.check()?;
            if self.builds.is_none()
                || self.key.is_some()
                || self.fallback.is_some()
                || !self.fixed.is_empty()
                || !self.objects.is_empty()
                || !self.documents.is_empty()
                || !self.allow.is_empty()
            {
                return Err("files.cache requires files.builds and no permanent file routes, fallback or human writers".into());
            }
        }
        if let Some(url) = &self.fallback {
            let host = url.strip_prefix("https://").unwrap_or_default();
            if host.is_empty() || host.ends_with('/') || host.contains(['?', '#', '@', ' ']) {
                return Err(format!(
                    "files.fallback {url:?} is not an https:// address without a trailing slash"
                ));
            }
        }
        if let Some(name) = self
            .allow
            .iter()
            .find(|name| !access.contains(name.as_str()))
        {
            return Err(format!("files.allow {name:?} is not in access"));
        }
        if let Some(setting) = &self.builds
            && !safe_path(&setting.replace('.', "/"))
        {
            return Err(format!(
                "files.builds {setting:?} is not the name of a setting"
            ));
        }
        for path in self.key.iter().chain(self.fixed.keys()) {
            if path.contains(['{', '}']) || !safe_path(path) {
                return Err(format!("files: {path:?} is not an address"));
            }
        }
        for route in &self.objects {
            let pattern = Pattern::parse(&route.path)?;
            if matches!(pattern.hole, Hole::Name) {
                return Err(format!(
                    "files.objects {:?} needs {{sha256.nix32}} or {{sha256.hex}}",
                    route.path
                ));
            }
            if !(1..=MAX_OBJECT_BYTES).contains(&route.max_bytes)
                || !(1..=MAX_UNPACKED_BYTES).contains(&route.max_unpacked_bytes)
            {
                return Err(format!(
                    "files.objects {:?}: max_bytes is at most {MAX_OBJECT_BYTES} and \
                     max_unpacked_bytes at most {MAX_UNPACKED_BYTES}",
                    route.path
                ));
            }
        }
        for route in &self.documents {
            let pattern = Pattern::parse(&route.path)?;
            if !matches!(pattern.hole, Hole::Name) {
                return Err(format!("files.documents {:?} needs {{name}}", route.path));
            }
            if !(1..=MAX_DOCUMENT_BYTES).contains(&route.max_bytes) {
                return Err(format!(
                    "files.documents {:?}: max_bytes is at most {MAX_DOCUMENT_BYTES}",
                    route.path
                ));
            }
            if !Regex::new(&route.object).is_ok_and(|regex| regex.captures_len() == 2) {
                return Err(format!(
                    "files.documents {:?}: object {:?} is not a regular expression with one group",
                    route.path, route.object
                ));
            }
            if !tools.contains(route.tool.as_str()) {
                return Err(format!(
                    "files.documents {:?}: {:?} is not a tool with access read",
                    route.path, route.tool
                ));
            }
        }
        Ok(())
    }
}

impl Files {
    /// The branches whose builds may store files, by an installation's `settings`.
    pub fn build_branches(&self, settings: &serde_json::Value) -> Vec<String> {
        let Some(setting) = &self.builds else {
            return Vec::new();
        };
        let listed = settings.pointer(&format!("/{}", setting.replace('.', "/")));
        listed
            .and_then(|listed| Vec::deserialize(listed).ok())
            .unwrap_or_default()
    }
}

impl DocumentRoute {
    /// The address of the object `document` says it is about.
    pub fn object_of<'d>(&self, document: &'d str) -> Option<&'d str> {
        let regex = Regex::new(&self.object).ok()?;
        Some(regex.captures(document)?.get(1)?.as_str())
    }
}

/// The part of an address that varies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hole {
    Nix32,
    Hex,
    Name,
}

/// An address with one part that varies.
struct Pattern<'a> {
    before: &'a str,
    hole: Hole,
    after: &'a str,
}

impl<'a> Pattern<'a> {
    fn parse(path: &'a str) -> Result<Self, String> {
        let invalid = || format!("files: {path:?} is not an address with one {{…}}");
        let (before, rest) = path.split_once('{').ok_or_else(invalid)?;
        let (hole, after) = rest.split_once('}').ok_or_else(invalid)?;
        let hole = match hole {
            "sha256.nix32" => Hole::Nix32,
            "sha256.hex" => Hole::Hex,
            "name" => Hole::Name,
            _ => return Err(invalid()),
        };
        if after.contains(['{', '}']) || !safe_path(&format!("{before}x{after}")) {
            return Err(invalid());
        }
        Ok(Self {
            before,
            hole,
            after,
        })
    }

    fn filling<'p>(&self, path: &'p str) -> Option<&'p str> {
        path.strip_prefix(self.before)?.strip_suffix(self.after)
    }

    fn digest(&self, path: &str) -> Option<[u8; 32]> {
        let text = self.filling(path)?;
        match self.hole {
            Hole::Nix32 => from_nix32(text),
            Hole::Hex if !text.contains(|c: char| c.is_ascii_uppercase()) => {
                hex::decode(text).ok()?.try_into().ok()
            }
            Hole::Hex | Hole::Name => None,
        }
    }

    fn name<'p>(&self, path: &'p str) -> Option<&'p str> {
        let name = self.filling(path)?;
        let valid = (1..=MAX_NAME_LEN).contains(&name.len())
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        (self.hole == Hole::Name && valid).then_some(name)
    }
}

/// Whether `path` is a relative path of plain segments, none of them starting with a dot.
fn safe_path(path: &str) -> bool {
    path.split('/').all(|segment| {
        !segment.is_empty()
            && !segment.starts_with('.')
            && segment
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

/// `bytes` in Nix's base 32, which starts from the last byte.
pub fn to_nix32(bytes: &[u8]) -> String {
    (0..(bytes.len() * 8).div_ceil(5))
        .rev()
        .map(|n| {
            let (byte, shift) = (n * 5 / 8, n * 5 % 8);
            let high = bytes.get(byte + 1).copied().unwrap_or(0);
            let pair = u16::from(bytes[byte]) | u16::from(high) << 8;
            char::from(NIX32[usize::from(pair >> shift & 31)])
        })
        .collect()
}

/// The SHA-256 digest `text` is in Nix's base 32.
pub fn from_nix32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 52 {
        return None;
    }
    let mut bytes = [0u8; 33];
    for (n, c) in text.bytes().rev().enumerate() {
        let value = u16::try_from(NIX32.iter().position(|known| *known == c)?).ok()?;
        let (byte, shift) = (n * 5 / 8, n * 5 % 8);
        let [low, high] = (value << shift).to_le_bytes();
        bytes[byte] |= low;
        bytes[byte + 1] |= high;
    }
    // 52 digits hold four bits more than a digest has.
    let (digest, rest) = bytes.split_at(32);
    (rest == [0]).then(|| digest.try_into().ok())?
}

/// The SHA-256 of `bytes`.
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn files() -> Files {
        serde_json::from_value(json!({
            "prefix": "nix",
            "key": "public-key",
            "fallback": "https://cache.nixos.org",
            "allow": ["push"],
            "static": {"nix-cache-info": {"content_type": "text/plain", "body": "StoreDir: /nix/store\n"}},
            "objects": [{"path": "nar/{sha256.nix32}.nar.zst", "unpack": "zstd",
                "content_type": "application/zstd", "max_bytes": 1000, "max_unpacked_bytes": 9000}],
            "documents": [{"path": "{name}.narinfo", "content_type": "text/x-nix-narinfo",
                "max_bytes": 65536, "object": "(?m)^URL: (\\S+)$", "tool": "describe"}],
        }))
        .expect("files")
    }

    fn check(files: &Files) -> Result<(), String> {
        files.check(&BTreeSet::from(["push"]), &BTreeSet::from(["describe"]))
    }

    #[test]
    fn writes_digests_as_nix_does() {
        // `nix hash convert --hash-algo sha256 --to nix32` of the empty input's digest.
        let digest = sha256(b"");
        let text = "0mdqa9w1p6cmli6976v4wi0sw9r4p5prkj7lzfd1877wk11c9c73";
        assert_eq!(to_nix32(&digest), text);
        assert_eq!(from_nix32(text), Some(digest));
        // The first digit can only be 0 or 1.
        assert_eq!(from_nix32(&text.replacen('0', "2", 1)), None);
        assert_eq!(from_nix32(&text.replacen('m', "e", 1)), None);
        assert_eq!(from_nix32(&text[1..]), None);
    }

    #[test]
    fn finds_what_an_address_is() {
        let files = files();
        assert_eq!(check(&files), Ok(()));
        let digest = sha256(b"nar");
        let nar = format!("nar/{}.nar.zst", to_nix32(&digest));
        assert!(matches!(files.find(&nar), Some(Address::Object(_, found)) if found == digest));
        assert!(matches!(
            files.find("abc.narinfo"),
            Some(Address::Document(_, "abc"))
        ));
        assert!(matches!(files.find("public-key"), Some(Address::Key)));
        assert!(matches!(
            files.find("nix-cache-info"),
            Some(Address::Fixed(_))
        ));
        for unknown in [
            "",
            "nar/abc.nar.zst",
            "../x.narinfo",
            "a/b.narinfo",
            ".narinfo",
            "other",
        ] {
            assert_eq!(files.find(unknown), None, "{unknown}");
        }
        let document = "StorePath: /nix/store/x\nURL: nar/1.nar.zst\nCompression: zstd\n";
        assert_eq!(
            files.documents[0].object_of(document),
            Some("nar/1.nar.zst")
        );
        assert_eq!(files.documents[0].object_of("NarSize: 1\n"), None);
    }

    #[test]
    fn a_setting_lists_the_branches_whose_builds_store_files() {
        let mut files = files();
        let settings = json!({"push": {"branches": ["main", "next"]}});
        assert!(files.build_branches(&settings).is_empty());
        files.builds = Some("push.branches".into());
        assert_eq!(check(&files), Ok(()));
        assert_eq!(files.build_branches(&settings), ["main", "next"]);
        for other in [
            json!({}),
            json!({"push": {"branches": "main"}}),
            json!(null),
        ] {
            assert!(files.build_branches(&other).is_empty(), "{other}");
        }
    }

    #[test]
    fn refuses_what_it_cannot_serve() {
        let refused = |change: &dyn Fn(&mut Files)| {
            let mut files = files();
            change(&mut files);
            check(&files).expect_err("refused")
        };
        assert!(refused(&|f| f.prefix = "api".into()).contains("prefix"));
        assert!(refused(&|f| f.fallback = Some("http://a.example".into())).contains("fallback"));
        assert!(refused(&|f| f.allow = vec!["other".into()]).contains("allow"));
        assert!(refused(&|f| f.builds = Some("push..branches".into())).contains("builds"));
        assert!(refused(&|f| f.key = Some("../key".into())).contains("address"));
        assert!(refused(&|f| f.objects[0].path = "nar/{name}.nar".into()).contains("sha256"));
        assert!(refused(&|f| f.objects[0].max_bytes = u64::MAX).contains("max_bytes"));
        assert!(refused(&|f| f.documents[0].path = "x.narinfo".into()).contains("address"));
        assert!(refused(&|f| f.documents[0].object = "URL".into()).contains("one group"));
        assert!(refused(&|f| f.documents[0].tool = "other".into()).contains("tool"));
    }
}
