//! An installation may offer expiring binary cache entries instead of permanent files.
//! The extension chooses the URL segments. Only contents addressed by their own digest
//! and small opaque entries keyed by a digest are supported.

use serde::{Deserialize, Serialize};

use super::{Address, safe_path};

/// Hard ceiling on what a repository may retain in one cache.
pub const MAX_CACHE_BYTES: u64 = 32 * 1024 * 1024 * 1024;

/// An extension's volatile store. Only the named branches' push jobs may write to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheRoutes {
    /// Directory for objects whose SHA-256 must equal the final path segment.
    pub objects: String,
    /// Directory for small values indexed by a SHA-256, independent of the value.
    pub records: String,
    /// Dotted path of the setting that limits the installation's stored bytes.
    pub capacity: String,
}

/// Which type of cache entry a request identifies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CacheEntry {
    /// Content-addressed data and its expected digest.
    Object([u8; 32]),
    /// An opaque record. Its digest names the inputs, not the record's contents.
    Record,
}

impl CacheRoutes {
    pub(super) fn check(&self) -> Result<(), String> {
        if self.objects == self.records
            || ![&self.objects, &self.records]
                .iter()
                .all(|s| tartan_config::access::valid_name(s))
        {
            return Err("files.cache requires two distinct directory names".into());
        }
        if self.capacity.contains('/') || !safe_path(&self.capacity.replace('.', "/")) {
            return Err("files.cache.capacity needs the name of a setting".into());
        }
        Ok(())
    }

    pub(super) fn find(&self, path: &str) -> Option<Address<'static>> {
        let (dir, key) = path.split_once('/')?;
        if key.len() != 64 || key.bytes().any(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let mut digest = [0; 32];
        hex::decode_to_slice(key, &mut digest).ok()?;
        if dir == self.objects {
            Some(Address::Cache(CacheEntry::Object(digest)))
        } else if dir == self.records {
            Some(Address::Cache(CacheEntry::Record))
        } else {
            None
        }
    }

    /// An absent, invalid or oversized limit disables writes.
    pub fn limit(&self, settings: &serde_json::Value) -> Option<u64> {
        settings
            .pointer(&format!("/{}", self.capacity.replace('.', "/")))
            .and_then(serde_json::Value::as_u64)
            .filter(|v| (1..=MAX_CACHE_BYTES).contains(v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Files;
    use serde_json::json;

    fn declaration() -> serde_json::Value {
        json!({
            "prefix":"build-cache", "builds":"push.branches",
            "cache":{"objects":"cas","records":"ac","capacity":"storage.max_bytes"}
        })
    }

    #[test]
    fn cache_directories_match_only_canonical_digests() {
        let files: Files = serde_json::from_value(declaration()).expect("cache");
        files
            .check(&Default::default(), &Default::default())
            .expect("valid");
        let digest = "ab".repeat(32);
        assert_eq!(
            files.find(&format!("cas/{digest}")),
            Some(Address::Cache(CacheEntry::Object([0xab; 32])))
        );
        assert_eq!(
            files.find(&format!("ac/{digest}")),
            Some(Address::Cache(CacheEntry::Record))
        );
        for invalid in [
            "ab".into(),
            "zz".repeat(32),
            digest.to_uppercase(),
            format!("{digest}/x"),
            format!("../{digest}"),
        ] {
            assert_eq!(files.find(&format!("ac/{invalid}")), None);
            assert_eq!(files.find(&format!("cas/{invalid}")), None);
        }
        let rules = files.cache.expect("rules");
        assert_eq!(rules.limit(&json!({"storage":{"max_bytes":42}})), Some(42));
        for limit in [
            json!(0),
            json!(-1),
            json!("100"),
            json!(MAX_CACHE_BYTES + 1),
        ] {
            assert_eq!(rules.limit(&json!({"storage":{"max_bytes":limit}})), None);
        }
    }

    #[test]
    fn volatile_routes_are_independent_of_permanent_files_and_cannot_redirect() {
        for (path, value) in [
            ("/cache/records", json!("cas")),
            ("/cache/objects", json!("../cas")),
            ("/cache/capacity", json!("limit/bytes")),
            ("/builds", json!(null)),
        ] {
            let mut declaration = declaration();
            *declaration.pointer_mut(path).expect("field") = value;
            let files: Files = serde_json::from_value(declaration).expect("files");
            assert!(
                files
                    .check(&Default::default(), &Default::default())
                    .is_err()
            );
        }
        let mut declaration = declaration();
        declaration["fallback"] = json!("https://elsewhere.example");
        let files: Files = serde_json::from_value(declaration).expect("files");
        assert!(
            files
                .check(&Default::default(), &Default::default())
                .is_err()
        );
    }
}
