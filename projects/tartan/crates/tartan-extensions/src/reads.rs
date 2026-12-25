//! A consumer can narrow an allowed read to a flat, versioned record. The provider's
//! access policy and input schema still apply. No provider code or guest-defined
//! expression runs in this projection.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Manifest;
use crate::contributions::{check_input, valid_contribution_id, validate_schema};

const MAX_PROJECTED_BYTES: usize = 8192;

/// One named projection of an existing read tool. The version belongs to this
/// consumer contract, independent of either package's version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadContract {
    /// Versioned name, e.g. `summary_v1`.
    pub name: String,
    /// The target from `permissions.calls`.
    pub extension: String,
    /// A declared tool with `access: read`.
    pub tool: String,
    /// Top-level object in the original reply.
    pub field: String,
    /// A closed object schema. Its properties select the fields to pass on.
    pub output: Value,
}

pub(crate) fn validate(manifest: &Manifest) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for read in &manifest.read_contracts {
        let versioned = read.name.rsplit_once("_v").is_some_and(|(id, version)| {
            !id.is_empty()
                && !version.is_empty()
                && !version.starts_with('0')
                && version.bytes().all(|b| b.is_ascii_digit())
        });
        if !versioned || !valid_contribution_id(&read.name) || !names.insert(&read.name) {
            return Err("readContracts needs unique names ending in _v<positive major>".into());
        }
        if !manifest
            .permissions
            .calls
            .get(&read.extension)
            .is_some_and(|tools| tools.contains(&read.tool))
            || !edges.insert((&read.extension, &read.tool))
        {
            return Err("each read contract must narrow a distinct permissions.calls entry".into());
        }
        let schema = &read.output;
        validate_schema(schema, 0)?;
        if !valid_contribution_id(&read.field)
            || schema["type"] != "object"
            || schema["additionalProperties"] != false
            || !schema["properties"].as_object().is_some_and(|props| {
                (1..=32).contains(&props.len())
                    && props.keys().all(|key| !key.is_empty() && key.len() <= 64)
                    && schema["required"].as_array().is_some_and(|fields| {
                        !fields.is_empty()
                            && fields
                                .iter()
                                .all(|f| f.as_str().is_some_and(|k| props.contains_key(k)))
                    })
                    && props.values().all(|prop| {
                        matches!(
                            prop["type"].as_str(),
                            Some("string" | "integer" | "number" | "boolean" | "null")
                        )
                    })
            })
        {
            return Err(
                "read contract needs a field and a closed output with 1–32 scalar properties"
                    .into(),
            );
        }
    }
    Ok(())
}

impl ReadContract {
    /// Project by moving the declared fields out of the one authorized result.
    /// Reject bad data without returning provider content or validation paths.
    pub fn project(&self, mut reply: Value) -> Option<String> {
        let row = reply.get_mut(&self.field)?.as_object_mut()?;
        let mut selected = serde_json::Map::new();
        for key in self.output["properties"].as_object()?.keys() {
            if let Some(value) = row.remove(key) {
                if value.is_array()
                    || value.is_object()
                    || value
                        .as_str()
                        .is_some_and(|s| s.len() > MAX_PROJECTED_BYTES)
                {
                    return None;
                }
                selected.insert(key.clone(), value);
            }
        }
        let value = Value::Object(selected);
        check_input(&self.output, &value).ok()?;
        let wire = json!({"contract": self.name, "value": value}).to_string();
        (wire.len() <= MAX_PROJECTED_BYTES).then_some(wire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPENSPEC: &str = include_str!("../../../extensions/openspec/tartan.json");

    #[test]
    fn a_contract_cannot_grant_access_or_redefine_another_projection() {
        let source: Value = serde_json::from_str(OPENSPEC).expect("manifest");
        let mut legacy = source.clone();
        legacy
            .as_object_mut()
            .expect("manifest")
            .remove("readContracts");
        assert!(
            Manifest::parse(legacy.to_string().as_bytes())
                .expect("legacy")
                .read_contracts
                .is_empty()
        );
        for (path, bad) in [
            ("/permissions/calls", json!({})),
            ("/readContracts/0/tool", json!("merge")),
            ("/readContracts/0/name", json!("unversioned")),
            ("/readContracts/0/output/required", json!(["unknown"])),
            (
                "/readContracts/0/output/properties/title/type",
                json!("array"),
            ),
            (
                "/readContracts/0/output/properties/head_sha/pattern",
                json!("["),
            ),
            ("/readContracts/0/output/additionalProperties", json!(true)),
        ] {
            let mut manifest = source.clone();
            *manifest.pointer_mut(path).expect("existing field") = bad;
            assert!(
                Manifest::parse(manifest.to_string().as_bytes()).is_err(),
                "{path}"
            );
        }
        let mut duplicate = source["readContracts"][0].clone();
        duplicate["name"] = json!("other_v1");
        let mut manifest = source;
        manifest["readContracts"]
            .as_array_mut()
            .expect("contracts")
            .push(duplicate);
        assert!(Manifest::parse(manifest.to_string().as_bytes()).is_err());
    }

    #[test]
    fn only_valid_summary_fields_cross_the_guest_boundary() {
        let manifest = Manifest::parse(OPENSPEC.as_bytes()).expect("OpenSpec");
        let contract = &manifest.read_contracts[0];
        let mut pull = json!({
            "number":188, "title":"Test selection", "state":"draft", "head":"feat/ci-select",
            "base_sha":"a".repeat(40), "head_sha":"b".repeat(40)
        });
        let expected = json!({"contract":"summary_v1","value":pull});
        pull["body"] = json!("private");
        let projected = contract
            .project(json!({"pull":pull, "history":["private"],"checks":["private"]}))
            .expect("valid result");
        assert_eq!(
            serde_json::from_str::<Value>(&projected).expect("json"),
            expected
        );
        assert!(contract.project(json!({})).is_none());
        for (key, bad) in [
            ("number", json!(0)),
            ("head_sha", json!("abc")),
            ("title", json!("x".repeat(257))),
            ("state", json!("other")),
            ("head", json!([])),
        ] {
            let mut row = pull.clone();
            row[key] = bad;
            assert!(contract.project(json!({"pull":row})).is_none(), "{key}");
        }
    }
}
