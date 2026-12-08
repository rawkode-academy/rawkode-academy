//! A malicious writer: an item's decrypted JSON, as another writer chose it,
//! deserialised and evaluated with CUE against a config whose `env` is fixed.
//! Exercises `CueEvaluator::evaluate`, `evaluate_isolated`, CUE error/warning
//! secret redaction using high-entropy canary secrets, and `ItemType`
//! (`dern.config`, `dern.link`, `dern.contacts`, `#Name`).
#![no_main]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use dern_core::item::{ItemPlaintext, ItemType};
use dern_core::schema::{ConfigModule, Evaluator as _, ItemData};
use dern_cue::{CueEvaluator, EvaluateOptions, core_types};
use libfuzzer_sys::fuzz_target;

const CANARY_PREFIX: &str = "DERN_CANARY_9f8e7d6c5b4a";

fn module() -> &'static ConfigModule {
    static MODULE: OnceLock<ConfigModule> = OnceLock::new();
    MODULE.get_or_init(|| {
        let mut module = core_types::module_with(&core_types::names()).unwrap();
        module.insert(
            "env.cue".into(),
            "package vault\n\nenv: FIXED: \"fixed\"\n".into(),
        );
        module
    })
}

fn canary_secret(data: &[u8]) -> String {
    let suffix: String = data
        .iter()
        .take(16)
        .map(|b| char::from(b"0123456789abcdef"[usize::from(b & 0x0f)]))
        .collect();
    format!("{CANARY_PREFIX}_{suffix}")
}

fn assert_canary_redacted(text: &str, canary: &str) {
    assert!(
        !text.contains(CANARY_PREFIX),
        "canary prefix leaked: {text}"
    );
    assert!(!text.contains(canary), "canary secret leaked: {text}");
}

fuzz_target!(|data: &[u8]| {
    let canary = canary_secret(data);
    let Ok(plaintext) = serde_json::from_slice::<ItemPlaintext>(data) else {
        return;
    };
    let kind = plaintext.kind.as_str();
    assert!(
        matches!(kind, ItemType::CONFIG | ItemType::LINK | ItemType::CONTACTS)
            || plaintext.kind.definition().is_some(),
        "accepted type {kind:?}"
    );
    let items = BTreeMap::from([(
        plaintext.name.clone(),
        ItemData {
            kind: plaintext.kind.clone(),
            fields: plaintext.fields.clone(),
        },
    )]);
    if let Ok(out) = CueEvaluator.evaluate(module(), &items) {
        assert_eq!(
            out.env,
            Some(BTreeMap::from([("FIXED".to_owned(), "fixed".to_owned())]))
        );
    }

    // Exercise quarantine isolation against a protected owner item and verify
    // high-entropy canary secrets are scrubbed from both errors and warnings.
    if !matches!(plaintext.name.as_str(), "owner_fixed" | "canary_bad_db") {
        let mut iso_items = items;
        iso_items.insert(
            "owner_fixed".into(),
            ItemData {
                kind: ItemType::parse("#Secret").unwrap(),
                fields: BTreeMap::from([("value".into(), "keep-me".into())]),
            },
        );
        iso_items.insert(
            "canary_bad_db".into(),
            ItemData {
                kind: ItemType::parse("#Database").unwrap(),
                fields: BTreeMap::from([
                    ("user".into(), "app".into()),
                    ("password".into(), canary.clone()),
                    ("host".into(), String::new()),
                ]),
            },
        );
        if let Err(err) = CueEvaluator.evaluate(module(), &iso_items) {
            assert_canary_redacted(&err.to_string(), &canary);
        }
        let protected = BTreeSet::from(["owner_fixed".to_owned()]);
        match CueEvaluator.evaluate_isolated(
            module(),
            &iso_items,
            &protected,
            &EvaluateOptions::default(),
        ) {
            Ok((out, warnings)) => {
                assert_eq!(
                    out.env,
                    Some(BTreeMap::from([("FIXED".to_owned(), "fixed".to_owned())]))
                );
                assert!(out.items.contains_key("owner_fixed"));
                for w in &warnings {
                    assert_canary_redacted(w, &canary);
                }
            }
            Err(err) => assert_canary_redacted(&err.to_string(), &canary),
        }
    }
});
