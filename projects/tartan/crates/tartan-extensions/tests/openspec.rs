//! Run the packaged OpenSpec component with read rights and no stored data.
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde_json::Value;
use tartan_extensions::{
    CallEnvironment, CallLimits, EntityRef, ExtensionPackage, ExtensionRuntime, InstallMode,
    SlotContext, SqlBackend, SqlRows, SqlValue,
};

struct NoStorage;

#[async_trait]
impl SqlBackend for NoStorage {
    async fn exec(&self, _: &str, _: Vec<SqlValue>) -> Result<SqlRows> {
        bail!("unexpected write")
    }

    async fn exec_read_only(&self, _: &str, _: Vec<SqlValue>) -> Result<SqlRows> {
        bail!("unexpected read")
    }

    async fn exec_script(&self, _: &str) -> Result<()> {
        bail!("unexpected migration")
    }
}

#[tokio::test]
#[ignore = "needs TARTAN_OPENSPEC_PACKAGE; run scripts/e2e.sh"]
async fn openspec_tab_renders_the_repository_layout() -> Result<()> {
    let dir = std::env::var("TARTAN_OPENSPEC_PACKAGE")?;
    let package = ExtensionPackage::from_dir(Path::new(&dir))?;
    let tab = package
        .manifest
        .contributes
        .render_target("specs")
        .expect("tab");
    assert_eq!(tab.slot, "repo.tab");
    let component = ExtensionRuntime::new()?.compile(&package.component)?;
    let env = || CallEnvironment {
        sql: Arc::new(NoStorage),
        config: "{}".into(),
        installation: "{}".to_owned(),
        limits: CallLimits::default(),
        label: package.manifest.id.clone(),
        caller: None,
        git: None,
        builds: None,
        statements: None,
    };
    let mut context = SlotContext {
        slot: Some(tab.slot),
        contribution: Some(tab.contribution),
        node: "node".into(),
        repo: Some("repo".into()),
        git_ref: None,
        path: None,
        entity: None,
        viewer: None,
        rights: vec!["read".into()],
        route: vec![],
        mode: InstallMode::Enforce,
        extra: None,
    };
    let page = component
        .render(env(), &tab.renderer, &context, "{}")
        .await?;
    let doc: Value = serde_json::from_str(&page.result.expect("rendered"))?;
    assert_eq!(doc["v"], 2);
    assert_eq!(doc["root"]["t"], "markdownLibrary");
    let groups = &doc["root"]["collections"];
    assert_eq!(groups[0]["path"], "openspec/specs");
    assert_eq!(groups[0]["index"], "spec.md");
    assert_eq!(groups[1]["path"], "openspec/changes");
    assert_eq!(groups[1]["exclude"], "archive");
    assert_eq!(groups[1]["nested"]["index"], "spec.md");
    assert_eq!(groups[1]["branches"], true);
    assert_eq!(
        groups[1]["proposals"],
        serde_json::json!({"tool": "proposals", "entity": "pull"})
    );
    assert_eq!(doc["root"]["projects"], "openspec");
    assert_eq!(groups[1]["progress"], "tasks.md");
    assert_eq!(groups[2]["path"], "openspec/changes/archive");
    assert_eq!(groups[2].get("branches"), None);
    let outline = &doc["root"]["outline"];
    assert_eq!(outline["label"], "Design decisions");
    assert_eq!(outline["file"], "design.md");
    assert_eq!(outline["section"], "Decisions");
    assert_eq!(
        outline["from"],
        serde_json::json!(["openspec/changes", "openspec/changes/archive"])
    );

    context.extra = Some(r#"{"project":{"name":"tartan","root":"projects/tartan"}}"#.into());
    let page = component
        .render(env(), &tab.renderer, &context, "{}")
        .await?;
    let doc: Value = serde_json::from_str(&page.result.expect("project page"))?;
    let groups = &doc["root"]["collections"];
    assert_eq!(groups[0]["path"], "projects/tartan/openspec/specs");
    assert_eq!(groups[1]["path"], "projects/tartan/openspec/changes");
    assert_eq!(
        groups[2]["path"],
        "projects/tartan/openspec/changes/archive"
    );
    assert_eq!(
        doc["root"]["outline"]["from"][1],
        "projects/tartan/openspec/changes/archive"
    );
    // A project has its own documents, so it lists no other projects.
    assert_eq!(doc["root"].get("projects"), None);

    let view = package
        .manifest
        .contributes
        .render_target("spec")
        .expect("view");
    assert_eq!(view.slot, "entity.view:pull");
    context.slot = Some(view.slot);
    context.contribution = Some(view.contribution);
    context.entity = Some(EntityRef {
        kind: "pull".into(),
        id: "118".into(),
    });
    let page = component
        .render(env(), &view.renderer, &context, "{}")
        .await?;
    let doc: Value = serde_json::from_str(&page.result.expect("specification view"))?;
    assert_eq!(
        doc["root"],
        serde_json::json!({"t": "specReview", "tool": "review", "args": {"number": 118}})
    );
    Ok(())
}
