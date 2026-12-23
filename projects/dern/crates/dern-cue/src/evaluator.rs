//! [`Evaluator`] backed by rscue, evaluating purely in memory (see `backend`).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use dern_core::item::ItemPlaintext;
use dern_core::schema::{self, ConfigModule, Evaluated, Evaluator, ItemData};
use dern_core::{Error, Result};
use zeroize::Zeroizing;

use crate::PACKAGE;
use crate::backend::{self, BackendError, OverlayOptions};

/// Name of the generated file that carries item values into the evaluation.
const ITEMS_FILE: &str = "zz_dern_items.cue";

/// Optional registry pin file.
const SUM_FILE: &str = "cue.mod/sum.cue";

/// Wall-clock time after which isolating a vault's failing items quarantines
/// the ones it has not checked, so a writer's items cannot stall every
/// member's evaluation.
const ISOLATION_TIME_BUDGET: Duration = Duration::from_secs(60);

/// Options for CUE evaluation.
#[derive(Debug, Clone)]
pub struct EvaluateOptions {
    /// Allow external CUE registry fetches. Disabled by default. The
    /// in-process evaluator never contacts a registry, so enabling this only
    /// changes validation (`cue.mod/sum.cue` must then be present); a module
    /// that declares dependencies is still refused.
    pub allow_registry: bool,
    /// Maximum wall-clock duration allowed for one evaluation.
    pub timeout: Duration,
    /// Maximum JSON output bytes accepted from the evaluator.
    pub max_output_bytes: usize,
}

impl Default for EvaluateOptions {
    fn default() -> Self {
        Self {
            allow_registry: false,
            timeout: backend::DEFAULT_TIMEOUT,
            max_output_bytes: backend::DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}

/// Evaluates vault config modules with CUE purely in memory.
///
/// Modules and generated item values are handed to rscue through an
/// in-memory file system; zero plaintext vault secrets ever touch disk,
/// `/tmp`, `/dev/shm`, or any cache directory.
#[derive(Debug, Clone, Copy, Default)]
pub struct CueEvaluator;

/// A CUE string literal holding exactly `s`, using only printable ASCII:
/// quotes, backslashes (so `\(` cannot start an interpolation) and every
/// other character are escaped. CUE rejects some raw characters inside
/// source (a byte order mark, for one), so nothing is left raw.
fn cue_string(s: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(s.len() + 2));
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            ' '..='~' => out.push(c),
            c if u32::from(c) <= 0xFFFF => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => {
                let _ = write!(out, "\\U{:08x}", u32::from(c));
            }
        }
    }
    out.push('"');
    out
}

/// Renders item values as CUE into a zeroizing buffer. Names and values are
/// always string literals ([`cue_string`]), so they cannot inject
/// interpolations or code. The type is the only reference, and it is rebuilt
/// here as `#` plus an identifier checked by
/// [`dern_core::item::ItemType::definition`], never copied as text.
pub fn items_source(items: &BTreeMap<String, ItemData>) -> Result<Zeroizing<String>> {
    let mut src = Zeroizing::new(format!("package {PACKAGE}\n\nitems: {{\n"));
    for (name, item) in items {
        if item.kind.is_internal() {
            continue;
        }
        let definition = item.kind.definition().ok_or_else(|| {
            Error::malformed(
                "item type",
                format!(
                    "{name}: {:?} is not a CUE definition name",
                    item.kind.as_str()
                ),
            )
        })?;
        let mut rendered_fields = Zeroizing::new(String::new());
        for (i, (k, v)) in item.fields.iter().enumerate() {
            if i > 0 {
                rendered_fields.push_str(", ");
            }
            let ek = cue_string(k);
            let ev = cue_string(v);
            rendered_fields.push_str(&ek);
            rendered_fields.push_str(": ");
            rendered_fields.push_str(&ev);
        }
        let ename = cue_string(name);
        let _ = writeln!(
            src,
            "\t{}: #{definition} & {{{}}}",
            ename.as_str(),
            rendered_fields.as_str()
        );
    }
    src.push_str("}\n");
    Ok(src)
}

/// Scrubs concrete item secret values from CUE error messages so passwords,
/// PINs, card numbers, and private keys are never echoed in errors.
#[must_use]
pub fn redact_secrets(message: &str, items: &BTreeMap<String, ItemData>) -> String {
    let mut needles: Vec<String> = Vec::new();
    for item in items.values() {
        if item.kind.is_internal() {
            continue;
        }
        for val in item.fields.values() {
            if val.is_empty() {
                continue;
            }
            // Always scrub quoted literal forms and CUE/JSON inner escapes, even for short values.
            needles.push(format!("\"{val}\""));
            let cue_quoted = cue_string(val);
            needles.push((*cue_quoted).clone());
            if let Some(inner) = cue_quoted
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                && inner.len() >= 4
            {
                needles.push(inner.to_owned());
            }
            if let Ok(json_quoted) = serde_json::to_string(val) {
                if let Some(inner) = json_quoted
                    .strip_prefix('"')
                    .and_then(|s| s.strip_suffix('"'))
                    && inner.len() >= 4
                {
                    needles.push(inner.to_owned());
                }
                needles.push(json_quoted);
            }
            // For values >= 4 chars, scrub raw occurrences and multiline lines.
            if val.len() >= 4 {
                needles.push(val.clone());
                let trimmed = val.trim();
                if trimmed.len() >= 4 {
                    needles.push(trimmed.to_owned());
                }
                for line in val.lines() {
                    let l = line.trim();
                    if l.len() >= 4 {
                        needles.push(l.to_owned());
                        let cue_l = cue_string(l);
                        if let Some(inner) =
                            cue_l.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
                            && inner.len() >= 4
                        {
                            needles.push(inner.to_owned());
                        }
                    }
                }
            }
        }
    }
    needles.sort_by_key(|s| std::cmp::Reverse(s.len()));
    needles.dedup();

    let mut out = message.to_owned();
    for needle in needles {
        if out.contains(&needle) {
            out = out.replace(&needle, "[REDACTED]");
        }
    }
    out
}

fn json_type_name(v: &serde_json::Value) -> &'static str {
    match v {
        serde_json::Value::Null => "null",
        serde_json::Value::Bool(_) => "boolean",
        serde_json::Value::Number(_) => "number",
        serde_json::Value::String(_) => "string",
        serde_json::Value::Array(_) => "array",
        serde_json::Value::Object(_) => "struct",
    }
}

/// CUE exports non-concrete values (a required field that was never given) as
/// `null`; item fields are always strings, so any `null` means the item is
/// incomplete.
fn first_incomplete(value: &serde_json::Value, path: &str) -> Option<String> {
    match value {
        serde_json::Value::Null => Some(path.to_owned()),
        serde_json::Value::Object(m) => m
            .iter()
            .find_map(|(k, v)| first_incomplete(v, &format!("{path}.{k}"))),
        serde_json::Value::Array(a) => a
            .iter()
            .enumerate()
            .find_map(|(i, v)| first_incomplete(v, &format!("{path}[{i}]"))),
        _ => None,
    }
}

fn validate_module_files(module: &ConfigModule, allow_registry: bool) -> Result<()> {
    // When opt-in registry resolution is active, `cue.mod/sum.cue` may be
    // present in the module even if `schema::validate_module` only permits
    // `cue.mod/module.cue`. Validate all other paths with `schema::validate_module`.
    if allow_registry && module.contains_key(SUM_FILE) {
        let mut without_sum = module.clone();
        without_sum.remove(SUM_FILE);
        schema::validate_module(&without_sum)?;
    } else {
        schema::validate_module(module)?;
    }

    let mut seen_lower = BTreeSet::new();
    for path in module.keys() {
        if path.eq_ignore_ascii_case(ITEMS_FILE) {
            return Err(Error::malformed(
                "config",
                format!("{ITEMS_FILE} is reserved"),
            ));
        }
        let lower = path.to_ascii_lowercase();
        if !seen_lower.insert(lower) {
            return Err(Error::malformed(
                "config",
                format!("case-insensitive path collision involving {path:?}"),
            ));
        }
    }
    if allow_registry && module.get(SUM_FILE).is_none_or(|s| s.trim().is_empty()) {
        return Err(Error::malformed(
            "config",
            "cue.mod/sum.cue pinning is required when external CUE registry fetches are enabled",
        ));
    }
    Ok(())
}

fn evaluate_overlay_sync(
    module: &ConfigModule,
    items: &BTreeMap<String, ItemData>,
    options: &EvaluateOptions,
) -> Result<Evaluated> {
    validate_module_files(module, options.allow_registry)?;

    let items_cue = items_source(items)?;
    let overlay_opts = OverlayOptions {
        package_name: PACKAGE.to_owned(),
        timeout: options.timeout,
        max_output_bytes: options.max_output_bytes,
    };
    let result = backend::evaluate_overlay(module, &[(ITEMS_FILE, &items_cue)], &overlay_opts);
    drop(items_cue);

    let root = result.map_err(|e| {
        let detail = redact_secrets(&e.to_string(), items);
        match e {
            BackendError::InvalidInput(_) => Error::malformed("config", detail),
            BackendError::Registry(_) | BackendError::Limit(_) | BackendError::Evaluation(_) => {
                Error::Protocol(format!("CUE: {detail}"))
            }
            BackendError::Internal(_) => Error::port("cue evaluator", detail),
        }
    })?;

    let items_out: BTreeMap<String, serde_json::Value> = root
        .get("items")
        .and_then(|v| v.as_object())
        .map_or_default(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    for name in items.keys().filter(|n| !items[*n].kind.is_internal()) {
        let value = items_out
            .get(name)
            .ok_or_else(|| Error::Protocol(format!("CUE: item {name} did not evaluate")))?;
        if let Some(path) = first_incomplete(value, name) {
            return Err(Error::Protocol(format!(
                "CUE: {path} is required but missing or incomplete"
            )));
        }
    }
    let env = match root.get("env") {
        None => None,
        Some(serde_json::Value::Object(m)) => Some(
            m.iter()
                .map(|(k, v)| match v {
                    serde_json::Value::String(s) => Ok((k.clone(), s.clone())),
                    other => Err(Error::Protocol(format!(
                        "CUE: env.{k} must be a string, got {}",
                        json_type_name(other)
                    ))),
                })
                .collect::<Result<_>>()?,
        ),
        Some(other) => {
            return Err(Error::Protocol(format!(
                "CUE: env must be a struct, got {}",
                json_type_name(other)
            )));
        }
    };
    Ok(Evaluated {
        items: items_out,
        env,
    })
}

impl CueEvaluator {
    /// Extracts CUE-evaluable schema input (`kind` + `fields`) from a rich
    /// [`ItemPlaintext`], keeping custom `sections`, `urls`, `tags`, `favorite`,
    /// `archived` and `attachments` outside closed CUE schemas.
    #[must_use]
    pub fn item_data(item: &ItemPlaintext) -> ItemData {
        ItemData {
            kind: item.kind.clone(),
            fields: item.fields.clone(),
        }
    }

    /// Evaluates rich [`ItemPlaintext`] items strictly against `module`'s CUE
    /// schemas on `fields` while preserving `sections`, `urls`, `tags`,
    /// `favorite`, `archived`, `deleted_at` and `attachments` intact.
    pub fn evaluate_plaintext(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemPlaintext>,
        options: &EvaluateOptions,
    ) -> Result<Evaluated> {
        let data: BTreeMap<String, ItemData> = items
            .iter()
            .filter(|(_, item)| !item.kind.is_internal() && !item.deleted)
            .map(|(name, item)| (name.clone(), Self::item_data(item)))
            .collect();
        self.evaluate_with_options(module, &data, options)
    }

    /// Evaluates `module` and `items` purely in memory with explicit options.
    ///
    /// Offloads the blocking evaluation off Tokio multi-thread worker
    /// threads automatically when invoked inside a multi-thread Tokio runtime.
    pub fn evaluate_with_options(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
        options: &EvaluateOptions,
    ) -> Result<Evaluated> {
        if let Ok(handle) = tokio::runtime::Handle::try_current()
            && matches!(
                handle.runtime_flavor(),
                tokio::runtime::RuntimeFlavor::MultiThread
            )
        {
            return tokio::task::block_in_place(|| evaluate_overlay_sync(module, items, options));
        }
        evaluate_overlay_sync(module, items, options)
    }

    /// Evaluates `module` and `items` asynchronously on a Tokio blocking
    /// thread (`spawn_blocking`).
    pub async fn evaluate_async(
        &self,
        module: ConfigModule,
        items: BTreeMap<String, ItemData>,
        options: EvaluateOptions,
    ) -> Result<Evaluated> {
        tokio::task::spawn_blocking(move || evaluate_overlay_sync(&module, &items, &options))
            .await
            .map_err(|e| Error::port("cue evaluator", format!("blocking task failed: {e}")))?
    }

    /// Evaluates `module` and `items` while isolating any malformed items not
    /// in `protected` (e.g., items from non-owner writers).
    ///
    /// If full evaluation fails, `protected` items are evaluated first; any
    /// unprotected item that fails validation is quarantined with a warning
    /// instead of breaking the whole vault, including one that makes the
    /// evaluator fail internally. The search runs at most
    /// [`schema::MAX_ISOLATION_EVALUATIONS`] evaluations and for about a
    /// minute; the unprotected items it has not checked by then are
    /// quarantined unchecked.
    pub fn evaluate_isolated(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
        protected: &BTreeSet<String>,
        options: &EvaluateOptions,
    ) -> Result<(Evaluated, Vec<String>)> {
        let started = Instant::now();
        schema::evaluate_isolated_with(
            |trial| self.evaluate_with_options(module, trial, options),
            || started.elapsed() >= ISOLATION_TIME_BUDGET,
            items,
            protected,
        )
    }
}

impl Evaluator for CueEvaluator {
    fn evaluate(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
    ) -> Result<Evaluated> {
        self.evaluate_with_options(module, items, &EvaluateOptions::default())
    }

    fn evaluate_isolated(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
        protected: &BTreeSet<String>,
    ) -> Result<(Evaluated, Vec<String>)> {
        CueEvaluator::evaluate_isolated(self, module, items, protected, &EvaluateOptions::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_types;
    use dern_core::item::ItemType;

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig { cases: 256, failure_persistence: None, ..Default::default() })]

        /// Field values are data, never CUE: quotes, backslashes and
        /// `\(...)` interpolations come back exactly as entered.
        #[test]
        fn values_cannot_inject_cue(value in "[ -~]{1,40}|.*\\\\\\(.*") {
            let module = core_types::module_with(&["Secret"]).unwrap();
            let items = BTreeMap::from([(
                "x".to_owned(),
                ItemData {
                    kind: ItemType::parse("#Secret").unwrap(),
                    fields: BTreeMap::from([("value".to_owned(), value.clone())]),
                },
            )]);
            match CueEvaluator.evaluate(&module, &items) {
                Ok(out) => proptest::prop_assert_eq!(out.items["x"]["value"].as_str(), Some(value.as_str())),
                // Only an empty value may be refused (`!=""`).
                Err(_) => proptest::prop_assert!(value.is_empty()),
            }
        }
    }

    fn item(kind: &str, fields: &[(&str, &str)]) -> ItemData {
        ItemData {
            kind: ItemType::parse(kind).unwrap(),
            fields: fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn validates_core_types_and_derives_fields() {
        let mut module = core_types::module_with(&core_types::names()).unwrap();
        module.insert(
            "env.cue".into(),
            "package vault\n\nenv: DATABASE_URL: items.db.url\n".into(),
        );
        let items = BTreeMap::from([
            (
                "db".to_owned(),
                item(
                    "#Database",
                    &[
                        ("user", "app"),
                        ("password", "p\\(w\")"),
                        ("host", "db"),
                        ("name", "prod"),
                    ],
                ),
            ),
            (
                "github".to_owned(),
                item("#Login", &[("password", "hunter2")]),
            ),
        ]);
        let out = CueEvaluator.evaluate(&module, &items).unwrap();
        assert_eq!(
            out.items["db"]["url"],
            "postgres://app:p%5C%28w%22%29@db:5432/prod"
        );
        assert_eq!(
            out.env.unwrap()["DATABASE_URL"],
            "postgres://app:p%5C%28w%22%29@db:5432/prod"
        );
    }

    #[test]
    fn database_url_percent_encodes_injection_characters() {
        let module = core_types::module_with(&["Database"]).unwrap();
        let items = BTreeMap::from([(
            "db".to_owned(),
            item(
                "#Database",
                &[
                    ("user", "app@evil.com:999"),
                    ("password", "pw@attacker#frag"),
                    ("host", "evil.internal?sslmode=disable"),
                    ("name", "prod?sslmode=disable#x"),
                ],
            ),
        )]);
        let out = CueEvaluator.evaluate(&module, &items).unwrap();
        let url = out.items["db"]["url"].as_str().unwrap();
        assert_eq!(
            url,
            "postgres://app%40evil.com%3A999:pw%40attacker%23frag@evil.internal%3Fsslmode%3Ddisable:5432/prod%3Fsslmode%3Ddisable%23x"
        );
    }

    #[test]
    fn login_url_and_credit_card_validation() {
        let module = core_types::module_with(&["Login", "CreditCard"]).unwrap();
        for ok_url in [
            "https://example.com/login",
            "http://localhost:8080",
            "androidapp://com.example.app",
            "androidapp://com.example.app?sha256=abcdef0123456789",
            "androidapp://com.example.app#sha256=abcdef0123456789",
        ] {
            let items = BTreeMap::from([(
                "l".to_owned(),
                item("#Login", &[("password", "secret"), ("url", ok_url)]),
            )]);
            assert!(CueEvaluator.evaluate(&module, &items).is_ok(), "{ok_url}");
        }
        for bad_url in [
            "ftp://example.com",
            "https://example.com with space",
            "androidapp://",
            "androidapp://com.example.app/path",
            "androidapp://user@evil",
            "androidapp://com.example.app with space",
            "https://example.com\n",
        ] {
            let items = BTreeMap::from([(
                "l".to_owned(),
                item("#Login", &[("password", "secret"), ("url", bad_url)]),
            )]);
            assert!(CueEvaluator.evaluate(&module, &items).is_err(), "{bad_url}");
        }

        let good_cc = BTreeMap::from([(
            "cc".to_owned(),
            item(
                "#CreditCard",
                &[
                    ("holder", "Alice"),
                    ("number", "4111 1111 1111 1111"),
                    ("expiry", "12/30"),
                    ("cvc", "123"),
                ],
            ),
        )]);
        assert!(CueEvaluator.evaluate(&module, &good_cc).is_ok());

        for bad_cc in [
            "            ",
            "000000000000",
            "4111 1111 1111 1112",
            " 4111111111111111",
            "4111  111111111111",
            "12345678901",
        ] {
            let items = BTreeMap::from([(
                "cc".to_owned(),
                item(
                    "#CreditCard",
                    &[
                        ("holder", "Alice"),
                        ("number", bad_cc),
                        ("expiry", "12/30"),
                        ("cvc", "123"),
                    ],
                ),
            )]);
            assert!(
                CueEvaluator.evaluate(&module, &items).is_err(),
                "{bad_cc:?}"
            );
        }
    }

    #[test]
    fn rejects_items_that_do_not_conform() {
        let module = core_types::module_with(&["Passport", "Login"]).unwrap();
        let bad = [
            item("#Passport", &[("number", "1"), ("country", "gb")]),
            item("#Login", &[("password", "x"), ("url", "ftp://x")]),
            item("#Login", &[("password", "x"), ("extra", "closed")]),
            item("#Secret", &[("value", "type not in this vault")]),
            item("#Login", &[("username", "missing password")]),
        ];
        for it in bad {
            let items = BTreeMap::from([("x".to_owned(), it.clone())]);
            assert!(CueEvaluator.evaluate(&module, &items).is_err(), "{it:?}");
        }
    }

    #[test]
    fn redacts_secret_values_from_cue_errors() {
        let module = core_types::module_with(&["CreditCard", "Login"]).unwrap();
        let secret_num = "4111 1111 1111 1112";
        let secret_pin = "987654";
        let items = BTreeMap::from([(
            "card".to_owned(),
            item(
                "#CreditCard",
                &[
                    ("holder", "Alice"),
                    ("number", secret_num),
                    ("expiry", "12/30"),
                    ("cvc", "999"),
                    ("pin", secret_pin),
                ],
            ),
        )]);
        let err = CueEvaluator
            .evaluate(&module, &items)
            .unwrap_err()
            .to_string();
        assert!(!err.contains(secret_num), "leaked card number in {err}");

        let login_items = BTreeMap::from([(
            "login".to_owned(),
            item(
                "#Login",
                &[("password", "SuperSecretPassword!"), ("url", "ftp://bad")],
            ),
        )]);
        let err = CueEvaluator
            .evaluate(&module, &login_items)
            .unwrap_err()
            .to_string();
        assert!(
            !err.contains("SuperSecretPassword!"),
            "leaked password in {err}"
        );
    }

    #[test]
    fn rejects_reserved_items_file_case_insensitively_and_external_registry() {
        let mut module = core_types::module_with(&["Secret"]).unwrap();
        module.insert("ZZ_DERN_ITEMS.cue".into(), "package vault\n".into());
        let err = CueEvaluator
            .evaluate(&module, &BTreeMap::new())
            .unwrap_err();
        assert!(err.to_string().contains("reserved"), "{err}");

        let mut ext_module = core_types::module_with(&["Secret"]).unwrap();
        ext_module.insert(
            "cue.mod/module.cue".into(),
            "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\ndeps: \"example.com/x@v0\": v: \"v0.1.0\"\n".into(),
        );
        ext_module.insert(
            "vault.cue".into(),
            "package vault\nimport \"example.com/x\"\na: x.Y\n".into(),
        );
        assert!(
            CueEvaluator
                .evaluate(&ext_module, &BTreeMap::new())
                .is_err()
        );
    }

    #[test]
    fn isolates_malformed_unprotected_writer_items() {
        let mut module = core_types::module_with(&["Login", "Secret"]).unwrap();
        module.insert(
            "env.cue".into(),
            "package vault\nenv: TOKEN: items.good.value\n".into(),
        );
        let items = BTreeMap::from([
            (
                "good".to_owned(),
                item("#Secret", &[("value", "ok-secret")]),
            ),
            (
                "writer_good".to_owned(),
                item("#Login", &[("password", "ok-pass")]),
            ),
            (
                "writer_bad".to_owned(),
                item("#Login", &[("username", "missing-password")]),
            ),
        ]);
        let protected = BTreeSet::from(["good".to_owned()]);
        let (eval, warnings) = CueEvaluator
            .evaluate_isolated(&module, &items, &protected, &EvaluateOptions::default())
            .unwrap();
        assert_eq!(eval.items["good"]["value"], "ok-secret");
        assert_eq!(eval.items["writer_good"]["password"], "ok-pass");
        assert!(!eval.items.contains_key("writer_bad"));
        assert_eq!(eval.env.unwrap()["TOKEN"], "ok-secret");
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("writer_bad"), "{warnings:?}");
    }

    #[test]
    fn custom_types_work_without_core_types() {
        let mut module = core_types::module_with(&[]).unwrap();
        module.insert(
            "wifi.cue".into(),
            "package vault\n\n#Wifi: {ssid: string, password: string, qr: \"WIFI:S:\\(ssid);P:\\(password);;\"}\n".into(),
        );
        let items = BTreeMap::from([(
            "home".to_owned(),
            item("#Wifi", &[("ssid", "dern"), ("password", "pw")]),
        )]);
        let out = CueEvaluator.evaluate(&module, &items).unwrap();
        assert_eq!(out.items["home"]["qr"], "WIFI:S:dern;P:pw;;");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evaluates_inside_tokio_multithread_and_async() {
        let module = core_types::module_with(&["Secret"]).unwrap();
        let items = BTreeMap::from([("s".to_owned(), item("#Secret", &[("value", "v")]))]);
        let out = CueEvaluator.evaluate(&module, &items).unwrap();
        assert_eq!(out.items["s"]["value"], "v");

        let out2 = CueEvaluator
            .evaluate_async(module, items, EvaluateOptions::default())
            .await
            .unwrap();
        assert_eq!(out2.items["s"]["value"], "v");
    }

    type CoreTypeCase<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

    fn assert_core_types_evaluate(cases: &[CoreTypeCase<'_>]) {
        let module = core_types::module_with(&core_types::names()).unwrap();
        let valid: BTreeMap<String, ItemData> = cases
            .iter()
            .map(|(name, kind, fields)| ((*name).to_owned(), item(kind, fields)))
            .collect();
        let out = CueEvaluator.evaluate(&module, &valid).unwrap();
        assert_eq!(out.items.len(), cases.len());
    }

    #[test]
    fn an_sso_login_needs_a_provider_and_takes_no_password() {
        let module = core_types::module_with(&core_types::names()).unwrap();
        let evaluates = |fields: &[(&str, &str)]| {
            let items = BTreeMap::from([("x".to_owned(), item("#SsoLogin", fields))]);
            CueEvaluator.evaluate(&module, &items).is_ok()
        };
        assert!(evaluates(&[("provider", "GitHub")]));
        assert!(evaluates(&[
            ("provider", "Google"),
            ("username", "alice"),
            ("url", "https://neon.example"),
        ]));
        assert!(!evaluates(&[("username", "alice")]));
        assert!(!evaluates(&[("provider", "")]));
        assert!(!evaluates(&[("provider", "GitHub"), ("password", "p")]));
        assert!(!evaluates(&[("provider", "GitHub"), ("url", "nope")]));
    }

    #[test]
    fn validates_new_identity_and_financial_core_types() {
        assert_eq!(core_types::names().len(), 21);
        assert_core_types_evaluate(&[
            (
                "passkey",
                "#Passkey",
                &[
                    ("rpId", "github.com"),
                    ("rpName", "GitHub"),
                    ("userName", "alice"),
                    ("credentialId", "cred-123"),
                    ("privateKey", "pem-or-jwk"),
                    ("signCount", "4"),
                ],
            ),
            (
                "bank",
                "#BankAccount",
                &[
                    ("bankName", "Example Bank"),
                    ("accountType", "checking"),
                    ("accountNumber", "1234 5678"),
                    ("iban", "GB29NWBK60161331926819"),
                    ("swiftBic", "NWBKGB2L"),
                    ("sortCode", "60-16-13"),
                ],
            ),
            (
                "wallet",
                "#CryptoWallet",
                &[
                    ("walletName", "Hardware"),
                    ("network", "ethereum"),
                    ("address", "0xabc123"),
                    ("derivationPath", "m/44'/60'/0'/0/0"),
                    ("pin", "123456"),
                ],
            ),
            (
                "identity",
                "#Identity",
                &[
                    ("firstName", "Alice"),
                    ("lastName", "Lovelace"),
                    ("email", "alice@example.com"),
                    ("phone", "+44 20 7946 0958"),
                    ("birthDate", "1990-05-01"),
                ],
            ),
            (
                "membership",
                "#Membership",
                &[
                    ("organization", "ACM"),
                    ("memberId", "ACM-9988"),
                    ("since", "2020-01-01"),
                    ("expires", "2027-01-01"),
                ],
            ),
        ]);
    }

    #[test]
    fn validates_new_infra_and_document_core_types() {
        assert_core_types_evaluate(&[
            (
                "license",
                "#SoftwareLicense",
                &[
                    ("product", "Sublime"),
                    ("licenseKey", "KEY-1234-5678"),
                    ("email", "alice@example.com"),
                    ("purchaseDate", "2026-01-10"),
                    ("website", "https://example.com"),
                ],
            ),
            (
                "server",
                "#Server",
                &[
                    ("host", "bastion.internal"),
                    ("port", "2222"),
                    ("username", "ops"),
                    ("adminUrl", "https://panel.internal"),
                ],
            ),
            (
                "wifi",
                "#WirelessRouter",
                &[
                    ("ssid", "Office-5G"),
                    ("password", "correct-horse-battery"),
                    ("security", "wpa3"),
                    ("macAddress", "AA:BB:CC:DD:EE:FF"),
                ],
            ),
            (
                "medical",
                "#MedicalRecord",
                &[
                    ("patientName", "Alice"),
                    ("date", "2026-03-01"),
                    ("bloodType", "O+"),
                    ("providerPhone", "+1 555 0100"),
                ],
            ),
            (
                "document",
                "#Document",
                &[
                    ("title", "Deed"),
                    ("category", "legal"),
                    ("issued", "2025-06-15"),
                ],
            ),
        ]);
    }

    #[test]
    fn rejects_invalid_new_core_types_and_credit_card_whitespace() {
        let module = core_types::module_with(&core_types::names()).unwrap();
        let invalid: &[(&str, &[(&str, &str)])] = &[
            (
                "#Passkey",
                &[
                    ("rpId", "https://github.com/bad"),
                    ("userName", "alice"),
                    ("credentialId", "c"),
                    ("privateKey", "k"),
                ],
            ),
            (
                "#BankAccount",
                &[("bankName", "Bank"), ("accountNumber", "        ")],
            ),
            (
                "#BankAccount",
                &[
                    ("bankName", "Bank"),
                    ("accountNumber", "123456"),
                    ("iban", "not-an-iban"),
                ],
            ),
            (
                "#CryptoWallet",
                &[("walletName", "W"), ("derivationPath", "invalid/path")],
            ),
            (
                "#SoftwareLicense",
                &[
                    ("product", "App"),
                    ("licenseKey", "K"),
                    ("email", "not-an-email"),
                ],
            ),
            (
                "#Identity",
                &[
                    ("firstName", "A"),
                    ("lastName", "B"),
                    ("phone", "   ---   "),
                ],
            ),
            ("#Server", &[("host", "bad host"), ("username", "ops")]),
            (
                "#WirelessRouter",
                &[
                    ("ssid", "Net"),
                    ("password", "pw"),
                    ("macAddress", "not-a-mac"),
                ],
            ),
            (
                "#MedicalRecord",
                &[("patientName", "A"), ("bloodType", "X+")],
            ),
            (
                "#Membership",
                &[
                    ("organization", "Club"),
                    ("memberId", "1"),
                    ("extra", "bad"),
                ],
            ),
            ("#Document", &[("title", "")]),
            (
                "#CreditCard",
                &[
                    ("holder", "   "),
                    ("number", "4111 1111 1111 1111"),
                    ("expiry", "12/30"),
                    ("cvc", "123"),
                ],
            ),
            (
                "#CreditCard",
                &[
                    ("holder", "Alice"),
                    ("number", "4111 1111 1111 1111 "),
                    ("expiry", "12/30"),
                    ("cvc", "123"),
                ],
            ),
        ];
        for (kind, fields) in invalid {
            let it = item(kind, fields);
            let one = BTreeMap::from([("bad".to_owned(), it.clone())]);
            assert!(CueEvaluator.evaluate(&module, &one).is_err(), "{it:?}");
        }
    }

    #[test]
    fn evaluates_rich_item_plaintext_strictly_while_preserving_metadata() {
        use dern_core::encoding::Bytes;
        use dern_core::item::{
            AttachmentRef, CustomField, CustomFieldKind, CustomSection, UrlBinding, UrlMatchMode,
        };

        let module = core_types::module_with(&["Login"]).unwrap();
        let mut login_pt = ItemPlaintext::new("github", ItemType::parse("#Login").unwrap());
        login_pt.fields = BTreeMap::from([
            ("username".into(), "alice".into()),
            ("password".into(), "hunter2".into()),
        ]);
        login_pt.tags = vec!["work".into()];
        login_pt.favorite = true;
        login_pt.archived = true;
        login_pt.urls = vec![UrlBinding {
            url: "https://github.com/login".into(),
            mode: UrlMatchMode::Domain,
            label: Some("Primary".into()),
        }];
        login_pt.sections = vec![CustomSection {
            title: "Recovery".into(),
            fields: vec![CustomField {
                label: "Code".into(),
                value: "1234-5678".into(),
                kind: CustomFieldKind::Concealed,
            }],
        }];
        login_pt.attachments = vec![AttachmentRef {
            blob_id: "blob-1".into(),
            filename: "keys.txt".into(),
            mime_type: "text/plain".into(),
            size_bytes: 12,
            sha256_ciphertext: Bytes(vec![0xaa; 32]),
            blob_key: Bytes(vec![0xbb; 32]),
        }];

        let items = BTreeMap::from([("github".to_owned(), login_pt.clone())]);
        let evaluated = CueEvaluator
            .evaluate_plaintext(&module, &items, &EvaluateOptions::default())
            .unwrap();
        assert_eq!(evaluated.items["github"]["username"], "alice");
        assert_eq!(evaluated.items["github"]["password"], "hunter2");
        assert_eq!(items["github"].sections.len(), 1);
        assert_eq!(items["github"].urls.len(), 1);
        assert_eq!(items["github"].tags, vec!["work"]);
        assert!(items["github"].favorite);
        assert!(items["github"].archived);
        assert_eq!(items["github"].attachments.len(), 1);

        // Unknown CUE schema fields are still rejected even when custom sections exist.
        let mut bad_pt = login_pt;
        bad_pt.fields.insert("extra".into(), "not-allowed".into());
        let bad_items = BTreeMap::from([("github".to_owned(), bad_pt)]);
        assert!(
            CueEvaluator
                .evaluate_plaintext(&module, &bad_items, &EvaluateOptions::default())
                .is_err()
        );
    }

    #[test]
    fn dern_attributes_evaluate_cleanly_without_json_leakage() {
        let mut module = core_types::module_with(&core_types::names()).unwrap();
        module.insert(
            "custom.cue".into(),
            r#"package vault

#CustomService: {
	host:     string & !="" @dern(primary)
	port?:    string @dern(secondary, hint="8443")
	apiToken: string & !="" @dern(tier=tertiary, secret)
}
"#
            .into(),
        );

        let items = BTreeMap::from([
            (
                "login".to_owned(),
                item(
                    "#Login",
                    &[
                        ("username", "alice"),
                        ("password", "correct-horse-battery"),
                        ("url", "https://example.com"),
                    ],
                ),
            ),
            (
                "svc".to_owned(),
                item(
                    "#CustomService",
                    &[("host", "api.example.com"), ("apiToken", "tok_live_123")],
                ),
            ),
        ]);
        let evaluated = CueEvaluator.evaluate(&module, &items).unwrap();
        assert_eq!(evaluated.items["login"]["username"], "alice");
        assert_eq!(evaluated.items["login"]["url"], "https://example.com");
        assert_eq!(evaluated.items["svc"]["host"], "api.example.com");
        assert_eq!(evaluated.items["svc"]["apiToken"], "tok_live_123");
        let serialized = serde_json::to_string(&evaluated.items).unwrap();
        assert!(!serialized.contains("@dern"));
    }

    #[test]
    fn redact_secrets_scrubs_escaped_and_multiline_secrets() {
        let pt = item(
            "#Login",
            &[
                ("password", "line1\nsecret-two\n\"quoted\"\\x"),
                ("token", "note-\"secret\"\\trail"),
            ],
        );
        let items = BTreeMap::from([("github".to_owned(), pt)]);
        let raw = r#"error evaluating items.github.password: "line1\nsecret-two\n\"quoted\"\\x" and "note-\"secret\"\\trail""#;
        let redacted = redact_secrets(raw, &items);
        assert!(!redacted.contains("secret-two"));
        assert!(!redacted.contains("quoted"));
        assert!(!redacted.contains("trail"));
    }
}
