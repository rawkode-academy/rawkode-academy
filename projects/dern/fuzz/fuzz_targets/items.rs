//! A malicious writer: an item's decrypted JSON, as another writer chose it,
//! deserialised and evaluated with CUE against a config whose `env` is fixed.
//! Whatever the item says, it never adds to or changes `env`.
#![no_main]

use std::collections::BTreeMap;
use std::sync::OnceLock;

use dern_core::item::ItemPlaintext;
use dern_core::schema::{ConfigModule, Evaluator as _, ItemData};
use dern_cue::{CueEvaluator, core_types};
use libfuzzer_sys::fuzz_target;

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

fuzz_target!(|data: &[u8]| {
    let Ok(plaintext) = serde_json::from_slice::<ItemPlaintext>(data) else {
        return;
    };
    let kind = plaintext.kind.as_str();
    assert!(
        matches!(kind, "dern.config" | "dern.link") || plaintext.kind.definition().is_some(),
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
});
