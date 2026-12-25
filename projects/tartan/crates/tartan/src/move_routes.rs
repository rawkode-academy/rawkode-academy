//! Moving an item between installations of the same extension across a repository and its
//! projects (spec issues-extension, *Moving an issue to another installation*):
//! `POST /-/api/tree/<repo>/-/[projects/<name>/]issues/<number>/move` with
//! `{"to": "<project>", "extension"?: "<extension-id>"}` (`""` for the repository's own
//! installation).
//!
//! Any extension that declares the `export`, `import`, and `moved` transfer tools in its
//! manifest can participate in cross-scope moves. When `extension` is omitted on the legacy
//! `/-/issues/<number>/move` route, it defaults to `issues.tartan.rawkode.academy` for
//! backwards compatibility.
//!
//! Issues reserves a single destination at the source before importing.
//! Each retry uses the same transfer id and immutable snapshot or returns the
//! completed receipt. Other extensions may keep the original three tools.

use std::sync::Arc;

use axum::Json;
use serde::Deserialize;
use serde_json::{Value, json};
use tartan_forge::{
    InstallationInfo, InstallationQuery, NodeInfo, PackageQuery, forge_handle, repo_handle,
};

use crate::ApiError;
use crate::access::Principal;
use crate::gateway::GatewayState;

/// Default extension ID used by the backwards-compatible `/-/issues/<number>/move` route when
/// no `extension` field is supplied in the request body.
const LEGACY_ISSUES_EXTENSION: &str = "issues.tartan.rawkode.academy";

const REQUIRED_TRANSFER_TOOLS: [&str; 3] = ["export", "import", "moved"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveBody {
    /// The target project's name, `""` for the repository.
    to: String,
    /// Optional installed extension ID; defaults to [`LEGACY_ISSUES_EXTENSION`] when omitted.
    #[serde(default)]
    extension: Option<String>,
}

/// Wire keys declared by a transfer-capable extension's `export` and `import` tools.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TransferContract {
    display_name: String,
    export_key: &'static str,
    import_key: &'static str,
    reserves: bool,
}

/// Decide which contract both installations can honor before calling either
/// guest. A partial upgrade must never silently drop a reservation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TransferProtocol {
    Export,
    Reserved,
}

impl TransferContract {
    fn protocol_to(&self, target: &Self, extension_id: &str) -> Result<TransferProtocol, ApiError> {
        match (self.reserves, target.reserves) {
            (true, true) => Ok(TransferProtocol::Reserved),
            (false, false) if extension_id != LEGACY_ISSUES_EXTENSION => {
                Ok(TransferProtocol::Export)
            }
            _ => Err(ApiError::Conflict(
                "both installations must support move reservations, upgrade them before moving"
                    .into(),
            )),
        }
    }
}

/// Validates that `extension_id` is a safe single URL path segment.
fn is_valid_extension_id(extension_id: &str) -> bool {
    !extension_id.is_empty()
        && extension_id.len() <= 255
        && extension_id != "."
        && extension_id != ".."
        && extension_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// How a scope is named to people: `the repository` or `project <name>`.
fn place(scope: &str) -> String {
    match scope {
        "" => "the repository".to_owned(),
        name => format!("project {name}"),
    }
}

/// The web path of item `number` for `extension_id` in `scope` of `repo`.
fn item_path(repo_path: &str, scope: &str, extension_id: &str, number: u64) -> String {
    match scope {
        "" => format!("/{repo_path}/-/x/{extension_id}/{number}"),
        name => format!("/{repo_path}/-/p/{name}/x/{extension_id}/{number}"),
    }
}

/// Validates that `manifest` declares the `export`, `import`, and `moved` transfer tools.
fn validate_transfer_capabilities(
    extension_id: &str,
    manifest: &Value,
) -> Result<TransferContract, ApiError> {
    let tools = manifest["contributes"]["tools"].as_array().ok_or_else(|| {
        ApiError::BadRequest(format!(
            "extension {extension_id} does not declare transfer tools"
        ))
    })?;
    for required in REQUIRED_TRANSFER_TOOLS {
        if !tools
            .iter()
            .any(|tool| tool["name"].as_str() == Some(required))
        {
            return Err(ApiError::BadRequest(format!(
                "extension {extension_id} does not declare required transfer tool `{required}`"
            )));
        }
    }
    let export_tool = tools
        .iter()
        .find(|tool| tool["name"].as_str() == Some("export"));
    let import_tool = tools
        .iter()
        .find(|tool| tool["name"].as_str() == Some("import"));

    let export_uses_item = export_tool
        .and_then(|t| t["output"]["properties"].as_object())
        .is_some_and(|props| props.contains_key("item") && !props.contains_key("issue"));
    let import_uses_items = import_tool
        .and_then(|t| t["input"]["properties"].as_object())
        .is_some_and(|props| props.contains_key("items") && !props.contains_key("issues"));

    let display_name = manifest["name"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(extension_id)
        .to_owned();

    let reserves = tools.iter().any(|t| t["name"] == "reserve-move")
        && import_tool.is_some_and(|t| t["input"]["properties"]["transferId"].is_object())
        && tools
            .iter()
            .any(|t| t["name"] == "moved" && t["input"]["properties"]["receipt"].is_object());
    Ok(TransferContract {
        display_name,
        reserves,
        export_key: if export_uses_item { "item" } else { "issue" },
        import_key: if import_uses_items { "items" } else { "issues" },
    })
}

async fn installation_manifest(
    state: &GatewayState,
    installation: &InstallationInfo,
) -> Result<Arc<Value>, ApiError> {
    let key = (
        installation.extension_id.clone(),
        installation.version.clone(),
        installation.digest.clone(),
    );
    if let Some(manifest) = state
        .access
        .manifests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned()
    {
        return Ok(manifest);
    }
    let package = forge_handle(&state.client)?
        .send(PackageQuery {
            id: installation.extension_id.clone(),
            version: installation.version.clone(),
        })
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "package {}@{}",
                installation.extension_id, installation.version
            ))
        })?;
    if package.digest != installation.digest {
        return Err(ApiError::Conflict(
            "installed package digest changed".to_owned(),
        ));
    }
    let manifest = Arc::new(package.manifest);
    state
        .access
        .manifests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(key, manifest.clone());
    Ok(manifest)
}

async fn require_transferable(
    state: &GatewayState,
    repo: &NodeInfo,
    scope: &str,
    extension_id: &str,
) -> Result<(InstallationInfo, TransferContract), ApiError> {
    let installation = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(InstallationQuery {
            project: scope.to_owned(),
            extension_id: extension_id.to_owned(),
        })
        .await?
        .ok_or_else(|| {
            ApiError::NotFound(format!(
                "extension {extension_id} on {} of {}",
                place(scope),
                repo.path
            ))
        })?;
    let manifest = installation_manifest(state, &installation).await?;
    let contract = validate_transfer_capabilities(extension_id, &manifest)?;
    Ok((installation, contract))
}

async fn tool(
    state: &GatewayState,
    repo: &NodeInfo,
    installation: &InstallationInfo,
    name: &str,
    args: Value,
    principal: &Principal,
) -> Result<Value, ApiError> {
    // A package replacement between phases must not switch protocols.
    let mut operation = crate::extension_routes::Operation::tool(name);
    operation.pin = Some(crate::extension_routes::pin_of(installation));
    crate::extension_routes::call_extension(
        state,
        repo,
        &installation.project,
        &installation.extension_id,
        operation,
        args,
        principal,
    )
    .await
    .map(|Json(value)| value)
}

#[derive(Deserialize)]
struct Receipt {
    number: u32,
    dropped: Vec<String>,
}

/// Moves item `number` of `extension_id` from `scope` of `repo` to target scope `to`.
pub(crate) async fn move_item(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    scope: &str,
    extension_id: &str,
    number: u32,
    to: &str,
) -> Result<Json<Value>, ApiError> {
    if !is_valid_extension_id(extension_id) {
        return Err(ApiError::BadRequest(format!(
            "invalid extension id {extension_id:?}"
        )));
    }
    if to == scope {
        return Err(ApiError::BadRequest(format!(
            "item #{number} is already in {}",
            place(scope)
        )));
    }
    if !to.is_empty() {
        crate::project_routes::project(state, repo, to).await?;
    }
    let (source, source_contract) = require_transferable(state, repo, scope, extension_id).await?;
    let (target_installation, target_contract) =
        require_transferable(state, repo, to, extension_id).await?;
    let protocol = source_contract.protocol_to(&target_contract, extension_id)?;
    let response = |target: u64, key: &str, dropped: &[String], changed: bool| {
        let mut destination = json!({ "project": to, "number": target,
            "path": item_path(&repo.path.to_string(), to, extension_id, target) });
        if extension_id == LEGACY_ISSUES_EXTENSION {
            destination["key"] = json!(key);
        }
        Json(json!({
            "extension": extension_id,
            "from": { "project": scope, "number": number },
            "to": destination,
            "dropped": dropped,
            "changed": changed,
        }))
    };
    let exported = if protocol == TransferProtocol::Reserved {
        tool(state, repo, &source, "reserve-move", json!({
            "number": number, "destination": place(to), "targetId": target_installation.installation_id
        }), principal).await?
    } else {
        tool(
            state,
            repo,
            &source,
            "export",
            json!({ "number": number }),
            principal,
        )
        .await?
    };
    let transfer = if protocol == TransferProtocol::Reserved {
        if let Some(saved) = exported.get("receipt") {
            let receipt: Receipt = serde_json::from_value(saved.clone())
                .map_err(|e| ApiError::Unavailable(anyhow::anyhow!("invalid move receipt: {e}")))?;
            // A receipt fixes the number, not its presentation. Read the
            // target through its pinned installation after a prefix change.
            let mut key = format!("#{}", receipt.number);
            if extension_id == LEGACY_ISSUES_EXTENSION && !to.is_empty() {
                let current = tool(
                    state,
                    repo,
                    &target_installation,
                    "get",
                    json!({"number": receipt.number}),
                    principal,
                )
                .await?;
                if let Some(label) = current["issue"]["key"].as_str() {
                    key = label.to_owned();
                }
            }
            return Ok(response(
                u64::from(receipt.number),
                &key,
                &receipt.dropped,
                false,
            ));
        }
        Some(
            exported["transferId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(|| ApiError::Unavailable(anyhow::anyhow!("missing transfer id")))?,
        )
    } else {
        None
    };
    let mut item = exported
        .get(source_contract.export_key)
        .or_else(|| exported.get("issue"))
        .or_else(|| exported.get("item"))
        .cloned()
        .unwrap_or(Value::Null);
    let Some(fields) = item.as_object_mut() else {
        return Err(ApiError::Unavailable(anyhow::anyhow!(
            "{} exported no item",
            source_contract.display_name
        )));
    };
    // Pinned Issues versions can export a null timestamp that their own
    // import manifest only accepts when omitted.
    if extension_id == LEGACY_ISSUES_EXTENSION && fields.get("closedAt").is_some_and(Value::is_null)
    {
        fields.remove("closedAt");
    }
    fields.remove("number");
    fields.insert("movedFrom".to_owned(), json!(format!("{scope}#{number}")));
    let mut request = json!({ "source": "tartan", target_contract.import_key: [item] });
    if let Some(id) = transfer {
        request["transferId"] = json!(id);
    }
    let imported = tool(
        state,
        repo,
        &target_installation,
        "import",
        request,
        principal,
    )
    .await?;
    let new_number = imported["imported"][0]
        .as_u64()
        .or_else(|| imported["skipped"][0].as_u64())
        .ok_or_else(|| {
            ApiError::Unavailable(anyhow::anyhow!(
                "{} imported nothing",
                target_contract.display_name
            ))
        })?;
    let dropped: Vec<String> = imported["dropped"][new_number.to_string()]
        .as_array()
        .map(|names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    // A retried move can return the already imported number under a new prefix.
    let mut key = format!("#{new_number}");
    if extension_id == LEGACY_ISSUES_EXTENSION
        && let Some(label) = imported["key"].as_str()
    {
        key = label.to_owned();
    }
    let target = format!("{} {key}", place(to));
    let link = item_path(&repo.path.to_string(), to, extension_id, new_number);
    let mut note = format!("Moved to [{target}]({link}).");
    if !dropped.is_empty() {
        note.push_str(&format!(
            " {} does not define {}, so {} left behind.",
            place(to),
            dropped.join(", "),
            if dropped.len() == 1 {
                "it was"
            } else {
                "they were"
            }
        ));
    }
    let mut mark = json!({ "number": number, "to": target, "note": note });
    if let Some(id) = transfer {
        // A prefix can change even between two successful retries. Use
        // the stable number for source-side idempotency and the key in the note.
        if extension_id == LEGACY_ISSUES_EXTENSION {
            mark["to"] = json!(format!("{} #{new_number}", place(to)));
        }
        mark["receipt"] = json!({ "number": new_number, "transferId": id, "dropped": dropped });
    }
    let marked = tool(state, repo, &source, "moved", mark, principal).await?;
    Ok(response(
        new_number,
        &key,
        &dropped,
        marked["changed"].as_bool().unwrap_or(false),
    ))
}

/// Backwards-compatible handler for `POST …/-/issues/<number>/move`: defaults to
/// [`LEGACY_ISSUES_EXTENSION`] unless the request body names another transfer-capable `extension`.
pub(crate) async fn move_issue(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
    scope: &str,
    number: u32,
    body: Value,
) -> Result<Json<Value>, ApiError> {
    let MoveBody { to, extension } = serde_json::from_value(body)
        .map_err(|error| ApiError::BadRequest(format!("the move body: {error}")))?;
    let extension_id = extension.as_deref().unwrap_or(LEGACY_ISSUES_EXTENSION);
    move_item(state, principal, repo, scope, extension_id, number, &to).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_named_for_people() {
        assert_eq!(place(""), "the repository");
        assert_eq!(place("web"), "project web");
    }

    #[test]
    fn item_paths_use_parameterized_extension_id() {
        assert_eq!(
            item_path("acme/mono", "", "issues.tartan.rawkode.academy", 7),
            "/acme/mono/-/x/issues.tartan.rawkode.academy/7"
        );
        assert_eq!(
            item_path("acme/mono", "web", "rfcs.example.org", 12),
            "/acme/mono/-/p/web/x/rfcs.example.org/12"
        );
    }

    #[test]
    fn extension_id_validation_rejects_traversal_and_separators() {
        assert!(is_valid_extension_id("issues.tartan.rawkode.academy"));
        assert!(is_valid_extension_id("rfc-tracker_v2.example"));
        for bad in ["", ".", "..", "a/b", "a?b", "a b", "ext#1"] {
            assert!(!is_valid_extension_id(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn transfer_capability_validation_requires_export_import_and_moved() {
        let issues_manifest = json!({
            "name": "Issues",
            "contributes": {
                "tools": [
                    { "name": "export", "output": { "properties": { "issue": { "type": "object" } } } },
                    { "name": "import", "input": { "properties": { "issues": { "type": "array" } } } },
                    { "name": "moved" }
                ]
            }
        });
        let contract =
            validate_transfer_capabilities("issues.tartan.rawkode.academy", &issues_manifest)
                .expect("issues manifest valid");
        assert_eq!(contract.display_name, "Issues");
        assert_eq!(contract.export_key, "issue");
        assert_eq!(contract.import_key, "issues");

        let generic_manifest = json!({
            "name": "RFCs",
            "contributes": {
                "tools": [
                    { "name": "export", "output": { "properties": { "item": { "type": "object" } } } },
                    { "name": "import", "input": { "properties": { "items": { "type": "array" } } } },
                    { "name": "moved" }
                ]
            }
        });
        let generic = validate_transfer_capabilities("rfcs.example.org", &generic_manifest)
            .expect("generic manifest valid");
        assert_eq!(generic.display_name, "RFCs");
        assert_eq!(generic.export_key, "item");
        assert_eq!(generic.import_key, "items");

        let incomplete = json!({
            "name": "Kanban",
            "contributes": {
                "tools": [
                    { "name": "export" },
                    { "name": "import" }
                ]
            }
        });
        let err = validate_transfer_capabilities("kanban.example", &incomplete)
            .expect_err("missing moved tool must be rejected");
        assert!(matches!(err, ApiError::BadRequest(msg) if msg.contains("moved")));
    }

    #[test]
    fn moves_wait_for_the_other_installation_to_upgrade() {
        let basic = json!({"contributes":{"tools":[
            {"name":"export"}, {"name":"import"}, {"name":"moved"}
        ]}});
        let old = validate_transfer_capabilities(LEGACY_ISSUES_EXTENSION, &basic).expect("old");
        let updated = json!({"contributes":{"tools":[
            {"name":"export"}, {"name":"reserve-move"},
            {"name":"import", "input":{"properties":{"transferId":{"type":"string"}}}},
            {"name":"moved", "input":{"properties":{"receipt":{"type":"object"}}}}
        ]}});
        let new = validate_transfer_capabilities(LEGACY_ISSUES_EXTENSION, &updated).expect("new");
        for (source, target) in [(&old, &old), (&old, &new), (&new, &old)] {
            assert!(matches!(
                source.protocol_to(target, LEGACY_ISSUES_EXTENSION),
                Err(ApiError::Conflict(_))
            ));
        }
        assert_eq!(
            new.protocol_to(&new, LEGACY_ISSUES_EXTENSION)
                .expect("both upgraded"),
            TransferProtocol::Reserved
        );
        assert_eq!(
            old.protocol_to(&old, "other.example")
                .expect("ordinary transfer"),
            TransferProtocol::Export
        );
        assert!(matches!(
            new.protocol_to(&old, "other.example"),
            Err(ApiError::Conflict(_))
        ));
    }

    #[test]
    fn move_body_supports_optional_extension_and_rejects_unknown_fields() {
        let legacy: MoveBody = serde_json::from_value(json!({ "to": "web" })).expect("legacy");
        assert_eq!(legacy.to, "web");
        assert_eq!(legacy.extension, None);

        let parameterized: MoveBody =
            serde_json::from_value(json!({ "to": "", "extension": "rfcs.example.org" }))
                .expect("parameterized");
        assert_eq!(parameterized.to, "");
        assert_eq!(parameterized.extension.as_deref(), Some("rfcs.example.org"));

        assert!(serde_json::from_value::<MoveBody>(json!({ "to": "web", "extra": 1 })).is_err());
    }
}
