//! Vault configuration and typed items.
//!
//! Each vault can carry a config module: a CUE module (`cue.mod/module.cue`
//! plus `*.cue` files in package `vault`) that defines item types such as
//! `#Passport`, derived fields and the `env` a vault exports. The module is
//! stored encrypted in the vault like any item. Evaluating it is behind the
//! [`Evaluator`] port, so the core does not depend on a CUE implementation.

use std::collections::{BTreeMap, BTreeSet};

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

    /// Evaluates `items` against `module`, isolating and quarantining any
    /// failing items not in `protected`. Returns `(evaluated, warnings)` where
    /// `warnings` describes each quarantined item.
    fn evaluate_isolated(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
        protected: &BTreeSet<String>,
    ) -> Result<(Evaluated, Vec<String>)> {
        evaluate_isolated_with(|trial| self.evaluate(module, trial), items, protected)
    }
}

/// Most evaluations one quarantine pass may run after the full evaluation
/// fails. Bisection costs about two evaluations per failing item at each
/// level, so this isolates a few bad items among thousands. A writer who
/// pushes more failing items than that makes evaluation fail rather than run
/// for a time that grows with their item count.
pub const MAX_ISOLATION_EVALUATIONS: usize = 128;

/// Evaluates `items` with `evaluate`; if that fails, bisects the items not in
/// `protected` to quarantine the failing ones, within
/// [`MAX_ISOLATION_EVALUATIONS`]. [`Error::Port`] from `evaluate` stops the
/// search, so an adapter can also give it a time budget.
pub fn evaluate_isolated_with<F>(
    mut evaluate: F,
    items: &BTreeMap<String, ItemData>,
    protected: &BTreeSet<String>,
) -> Result<(Evaluated, Vec<String>)>
where
    F: FnMut(&BTreeMap<String, ItemData>) -> Result<Evaluated>,
{
    match evaluate(items) {
        Ok(eval) => Ok((eval, Vec::new())),
        Err(e @ Error::Port { .. }) => Err(e),
        Err(full_err) => {
            let candidates: Vec<String> = items
                .keys()
                .filter(|k| !items[*k].kind.is_internal() && !protected.contains(*k))
                .cloned()
                .collect();
            if candidates.is_empty() {
                return Err(full_err);
            }
            let mut base: BTreeMap<String, ItemData> = items
                .iter()
                .filter(|(k, _)| protected.contains(*k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut search = Isolation {
                evaluate: &mut evaluate,
                all_items: items,
                remaining: MAX_ISOLATION_EVALUATIONS,
                warnings: Vec::new(),
            };
            search.isolate(&mut base, &candidates)?;
            let warnings = search.warnings;
            if warnings.is_empty() {
                return Err(full_err);
            }
            let eval = evaluate(&base)?;
            Ok((eval, warnings))
        }
    }
}

struct Isolation<'a, F> {
    evaluate: &'a mut F,
    all_items: &'a BTreeMap<String, ItemData>,
    remaining: usize,
    warnings: Vec<String>,
}

impl<F> Isolation<'_, F>
where
    F: FnMut(&BTreeMap<String, ItemData>) -> Result<Evaluated>,
{
    fn isolate(
        &mut self,
        accepted: &mut BTreeMap<String, ItemData>,
        candidates: &[String],
    ) -> Result<()> {
        if candidates.is_empty() {
            return Ok(());
        }
        if self.remaining == 0 {
            return Err(Error::Protocol(format!(
                "too many items fail the vault config to isolate them within \
                 {MAX_ISOLATION_EVALUATIONS} evaluations"
            )));
        }
        self.remaining -= 1;
        let mut trial = accepted.clone();
        for name in candidates {
            if let Some(data) = self.all_items.get(name) {
                trial.insert(name.clone(), data.clone());
            }
        }
        match (self.evaluate)(&trial) {
            Ok(_) => {
                *accepted = trial;
                Ok(())
            }
            Err(e @ Error::Port { .. }) => Err(e),
            Err(err) => {
                if candidates.len() == 1 {
                    let bad = &candidates[0];
                    self.warnings
                        .push(format!("quarantined malformed item {bad:?}: {err}"));
                    return Ok(());
                }
                let mid = candidates.len() / 2;
                self.isolate(accepted, &candidates[..mid])?;
                self.isolate(accepted, &candidates[mid..])
            }
        }
    }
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

fn is_windows_reserved(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or(component)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// Checks that a config path is safe to write under a vault's directory:
/// relative, no `..`, no hidden components, no Windows drive-relative/reserved
/// names or control characters, and either a `.cue` file,
/// `cue.mod/module.cue`, or `cue.mod/sum.cue`.
pub fn validate_module_path(path: &str) -> Result<()> {
    let bad = |why: &str| Err(Error::malformed("config path", format!("{path:?}: {why}")));
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains(':') {
        return bad("must be a relative path without drive letters");
    }
    if path.chars().any(char::is_control) {
        return bad("must not contain control characters");
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.iter().any(|p| {
        p.is_empty()
            || *p == "."
            || *p == ".."
            || p.starts_with('.')
            || p.ends_with('.')
            || p.ends_with(' ')
    }) {
        return bad("must not contain empty, dot, hidden or trailing-space components");
    }
    if parts.iter().any(|p| is_windows_reserved(p)) {
        return bad("must not use reserved device names");
    }
    let is_module = matches!(path, "cue.mod/module.cue" | "cue.mod/sum.cue");
    let is_source = std::path::Path::new(path)
        .extension()
        .is_some_and(|e| e == "cue")
        && !parts
            .first()
            .is_some_and(|p| p.eq_ignore_ascii_case("cue.mod"))
        && parts.len() <= 4;
    if !(is_module || is_source) {
        return bad("only *.cue files, cue.mod/module.cue and cue.mod/sum.cue are allowed");
    }
    if path.len() > 256 {
        return bad("too long");
    }
    Ok(())
}

/// Validates every path in a module and rejects case-insensitive collisions.
pub fn validate_module(module: &ConfigModule) -> Result<()> {
    if !module.contains_key("cue.mod/module.cue") {
        return Err(Error::malformed("config", "missing cue.mod/module.cue"));
    }
    let mut seen = BTreeSet::new();
    for path in module.keys() {
        validate_module_path(path)?;
        if !seen.insert(path.to_ascii_lowercase()) {
            return Err(Error::malformed(
                "config path",
                format!("{path:?}: collides case-insensitively with another path"),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unsafe_paths() {
        for ok in [
            "vault.cue",
            "types/core.cue",
            "cue.mod/module.cue",
            "cue.mod/sum.cue",
        ] {
            validate_module_path(ok).unwrap();
        }
        for bad in [
            "../x.cue",
            "/etc/passwd",
            "a/../../x.cue",
            ".dern/state.cue",
            "x.sh",
            "cue.mod/pkg/evil.cue",
            "cue.mod/other.cue",
            "cue.mod/SUM.cue",
            "CUE.MOD/sum.cue",
            "CUE.MOD/evil.cue",
            "a//b.cue",
            "a\\b.cue",
            "C:vault.cue",
            "C:/vault.cue",
            "vault.cue:stream",
            "CON.cue",
            "con.cue",
            "aux/vault.cue",
            "NUL.cue",
            "PRN.cue",
            "COM1.cue",
            "LPT9.cue",
            "a\0b.cue",
            "a\nb.cue",
        ] {
            assert!(validate_module_path(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn allows_sum_cue_with_module_cue_only() {
        let with_sum = BTreeMap::from([
            ("cue.mod/module.cue".into(), "module: \"x\"".into()),
            (
                "cue.mod/sum.cue".into(),
                "example.com/x@v0 v0.1.0 h1:...".into(),
            ),
            ("vault.cue".into(), "package vault".into()),
        ]);
        validate_module(&with_sum).unwrap();

        let sum_only = BTreeMap::from([
            (
                "cue.mod/sum.cue".into(),
                "example.com/x@v0 v0.1.0 h1:...".into(),
            ),
            ("vault.cue".into(), "package vault".into()),
        ]);
        assert!(validate_module(&sum_only).is_err());
    }

    /// Fails while any item named `bad-*` is present, counting calls.
    struct Picky(std::cell::Cell<usize>);

    impl Picky {
        fn evaluate(&self, items: &BTreeMap<String, ItemData>) -> Result<Evaluated> {
            self.0.set(self.0.get() + 1);
            if items.keys().any(|k| k.starts_with("bad-")) {
                return Err(Error::Protocol("does not conform".into()));
            }
            PassThrough.evaluate(&ConfigModule::new(), items)
        }
    }

    fn secrets(good: usize, bad: usize) -> BTreeMap<String, ItemData> {
        let item = || ItemData {
            kind: ItemType::parse("#Secret").unwrap(),
            fields: BTreeMap::new(),
        };
        (0..good)
            .map(|i| (format!("good-{i:04}"), item()))
            .chain((0..bad).map(|i| (format!("bad-{i:04}"), item())))
            .collect()
    }

    #[test]
    fn quarantines_a_few_failing_items() {
        let picky = Picky(std::cell::Cell::new(0));
        let items = secrets(500, 2);
        let (eval, warnings) =
            evaluate_isolated_with(|i| picky.evaluate(i), &items, &BTreeSet::new()).unwrap();
        assert_eq!(eval.items.len(), 500);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn gives_up_on_many_failing_items_within_the_budget() {
        let picky = Picky(std::cell::Cell::new(0));
        let items = secrets(10, 2_000);
        let result = evaluate_isolated_with(|i| picky.evaluate(i), &items, &BTreeSet::new());
        assert!(matches!(result, Err(Error::Protocol(_))));
        // The full evaluation, then at most the budget.
        assert!(picky.0.get() <= MAX_ISOLATION_EVALUATIONS + 1);
    }

    #[test]
    fn a_port_error_stops_isolation() {
        let calls = std::cell::Cell::new(0);
        let items = secrets(10, 10);
        let result = evaluate_isolated_with(
            |_| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    Err(Error::Protocol("does not conform".into()))
                } else {
                    Err(Error::port("evaluator", "out of time"))
                }
            },
            &items,
            &BTreeSet::new(),
        );
        assert!(matches!(result, Err(Error::Port { .. })));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn rejects_case_insensitive_module_collisions() {
        let m = BTreeMap::from([
            ("cue.mod/module.cue".into(), "module: \"x\"".into()),
            ("vault.cue".into(), "package vault".into()),
            ("Vault.cue".into(), "package vault".into()),
        ]);
        assert!(validate_module(&m).is_err());
    }
}
