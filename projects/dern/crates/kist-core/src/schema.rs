//! Vault configuration and typed items.
//!
//! Each vault can carry a config module: a CUE module (`cue.mod/module.cue`
//! plus `*.cue` files in package `vault`) that defines item types such as
//! `#Passport`, derived fields and the `env` a vault exports. The module is
//! stored encrypted in the vault like any item. Evaluating it is behind the
//! [`Evaluator`] port, so the core does not depend on a CUE implementation.

use std::collections::BTreeMap;

use crate::item::ItemType;
use crate::{Error, Result};

/// A vault's config module: relative path to file contents.
pub type ConfigModule = BTreeMap<String, String>;

/// One item as handed to the evaluator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemData {
    /// The item's type.
    pub kind: ItemType,
    /// Its fields.
    pub fields: BTreeMap<String, String>,
}

/// The result of evaluating a vault.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Evaluated {
    /// Every item, unified with its type, derived fields included.
    pub items: BTreeMap<String, serde_json::Value>,
    /// The vault's `env`, if its config defines one.
    pub env: Option<BTreeMap<String, String>>,
}

/// Validates and evaluates a vault's items against its config.
pub trait Evaluator: Send + Sync {
    /// Unifies `items` with `module` and returns the concrete result, or an
    /// error if any item does not conform.
    fn evaluate(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
    ) -> Result<Evaluated>;
}

/// Evaluator for vaults without a config: items are returned as their
/// fields, with no validation and no `env`.
#[derive(Debug, Clone, Copy, Default)]
pub struct PassThrough;

impl Evaluator for PassThrough {
    fn evaluate(
        &self,
        _module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
    ) -> Result<Evaluated> {
        Ok(Evaluated {
            items: items
                .iter()
                .map(|(name, item)| (name.clone(), serde_json::json!(item.fields)))
                .collect(),
            env: None,
        })
    }
}

/// Checks that a config path is safe to write under a vault's directory:
/// relative, no `..`, no hidden components, and either a `.cue` file or
/// `cue.mod/module.cue`.
pub fn validate_module_path(path: &str) -> Result<()> {
    let bad = |why: &str| Err(Error::malformed("config path", format!("{path:?}: {why}")));
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return bad("must be a relative path");
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == ".." || p.starts_with('.'))
    {
        return bad("must not contain empty, dot or hidden components");
    }
    let is_module = path == "cue.mod/module.cue";
    let is_source = std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e == "cue")
        && parts.first() != Some(&"cue.mod")
        && parts.len() <= 4;
    if !(is_module || is_source) {
        return bad("only *.cue files and cue.mod/module.cue are allowed");
    }
    if path.len() > 256 {
        return bad("too long");
    }
    Ok(())
}

/// Validates every path in a module.
pub fn validate_module(module: &ConfigModule) -> Result<()> {
    if !module.contains_key("cue.mod/module.cue") {
        return Err(Error::malformed("config", "missing cue.mod/module.cue"));
    }
    module.keys().try_for_each(|p| validate_module_path(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_paths() {
        for ok in ["vault.cue", "types/core.cue", "cue.mod/module.cue"] {
            validate_module_path(ok).unwrap();
        }
        for bad in [
            "../x.cue",
            "/etc/passwd",
            "a/../../x.cue",
            ".kist/state.cue",
            "x.sh",
            "cue.mod/pkg/evil.cue",
            "a//b.cue",
            "a\\b.cue",
        ] {
            assert!(validate_module_path(bad).is_err(), "{bad}");
        }
    }
}
