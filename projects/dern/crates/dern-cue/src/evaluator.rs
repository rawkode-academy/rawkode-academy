//! [`Evaluator`] backed by cuengine.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

use dern_core::schema::{self, ConfigModule, Evaluated, Evaluator, ItemData};
use dern_core::{Error, Result};

use crate::PACKAGE;

/// Name of the generated file that carries item values into the evaluation.
const ITEMS_FILE: &str = "zz_dern_items.cue";

/// Evaluates vault config modules with CUE.
///
/// cuengine evaluates modules on disk, so each evaluation writes the module
/// and the item values into a fresh directory, mode 0700 with 0600 files, in
/// `/dev/shm` where available so values stay in memory, and deletes it
/// immediately afterwards.
#[derive(Debug, Clone, Copy, Default)]
pub struct CueEvaluator;

fn write_file(root: &Path, rel: &str, contents: &str) -> Result<()> {
    let path = root.join(rel);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| Error::port("cue sandbox", e))?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&path)
        .map_err(|e| Error::port("cue sandbox", e))?;
    f.write_all(contents.as_bytes())
        .map_err(|e| Error::port("cue sandbox", e))
}

fn sandbox() -> Result<tempfile::TempDir> {
    let shm = Path::new("/dev/shm");
    let builder = {
        let mut b = tempfile::Builder::new();
        b.prefix("dern-eval-");
        b
    };
    if shm.is_dir()
        && let Ok(dir) = builder.tempdir_in(shm)
    {
        return Ok(dir);
    }
    builder.tempdir().map_err(|e| Error::port("cue sandbox", e))
}

/// A CUE string literal holding exactly `s`, using only printable ASCII:
/// quotes, backslashes (so `\(` cannot start an interpolation) and every
/// other character are escaped. CUE rejects some raw characters inside
/// source (a byte order mark, for one), so nothing is left raw.
fn cue_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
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

/// Renders item values as CUE. Names and values are always string
/// literals ([`cue_string`]), so they cannot inject interpolations or code.
/// The type is the only reference, and it is rebuilt here as `#` plus an
/// identifier checked by
/// [`dern_core::item::ItemType::definition`], never copied as text.
fn items_source(items: &BTreeMap<String, ItemData>) -> Result<String> {
    let mut src = format!("package {PACKAGE}\n\nitems: {{\n");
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
        let fields: Vec<String> = item
            .fields
            .iter()
            .map(|(k, v)| format!("{}: {}", cue_string(k), cue_string(v)))
            .collect();
        let _ = writeln!(
            src,
            "\t{}: #{definition} & {{{}}}",
            cue_string(name),
            fields.join(", ")
        );
    }
    src.push_str("}\n");
    Ok(src)
}

/// cuengine exports non-concrete values (a required field that was never
/// given) as `null`; item fields are always strings, so any `null` means the
/// item is incomplete.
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

impl Evaluator for CueEvaluator {
    fn evaluate(
        &self,
        module: &ConfigModule,
        items: &BTreeMap<String, ItemData>,
    ) -> Result<Evaluated> {
        schema::validate_module(module)?;
        if module.contains_key(ITEMS_FILE) {
            return Err(Error::malformed(
                "config",
                format!("{ITEMS_FILE} is reserved"),
            ));
        }
        let dir = sandbox()?;
        for (path, contents) in module {
            write_file(dir.path(), path, contents)?;
        }
        write_file(dir.path(), ITEMS_FILE, &items_source(items)?)?;

        let options = cuengine::ModuleEvalOptions {
            package_name: Some(PACKAGE.to_owned()),
            ..Default::default()
        };
        let result =
            cuengine::evaluate_module(dir.path(), PACKAGE, Some(&options)).map_err(|e| {
                Error::Protocol(
                    format!("CUE: {e}").replace(&dir.path().display().to_string(), "<vault>"),
                )
            })?;
        drop(dir);

        let root = result
            .instances
            .get(".")
            .or_else(|| result.instances.values().next())
            .ok_or_else(|| Error::Protocol("CUE produced no instance".into()))?;
        let items_out: BTreeMap<String, serde_json::Value> = root
            .get("items")
            .and_then(|v| v.as_object())
            .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default();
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
                            "CUE: env.{k} must be a string, got {other}"
                        ))),
                    })
                    .collect::<Result<_>>()?,
            ),
            Some(other) => {
                return Err(Error::Protocol(format!(
                    "CUE: env must be a struct, got {other}"
                )));
            }
        };
        Ok(Evaluated {
            items: items_out,
            env,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    use crate::core_types;
    use dern_core::item::ItemType;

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
            "postgres://app:p\\(w\")@db:5432/prod"
        );
        assert_eq!(
            out.env.unwrap()["DATABASE_URL"],
            "postgres://app:p\\(w\")@db:5432/prod"
        );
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
}
