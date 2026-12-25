//! Run the packaged Decisions component with read rights and no stored data.
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde_json::Value;
use tartan_extensions::{
    CallEnvironment, CallLimits, ExtensionPackage, ExtensionRuntime, InstallMode, SlotContext,
    SqlBackend, SqlRows, SqlValue,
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
#[ignore = "needs TARTAN_ADR_PACKAGE; run scripts/e2e.sh"]
async fn decisions_tab_renders_the_repository_layout() -> Result<()> {
    let dir = std::env::var("TARTAN_ADR_PACKAGE")?;
    let package = ExtensionPackage::from_dir(Path::new(&dir))?;
    let tab = package
        .manifest
        .contributes
        .render_target("decisions")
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
    let log = &doc["root"];
    assert_eq!(log["t"], "decisionLog");
    assert_eq!(log["paths"][0], "docs/adr");
    assert_eq!(log["statuses"][0]["value"], "proposed");
    assert_eq!(log["requireOwner"], true);

    context.route = vec![("record".into(), "7".into())];
    context.extra = Some(r#"{"project":{"name":"tartan","root":"projects/tartan"}}"#.into());
    let page = component
        .render(env(), &tab.renderer, &context, "{}")
        .await?;
    let doc: Value = serde_json::from_str(&page.result.expect("project page"))?;
    assert_eq!(doc["root"]["paths"][0], "projects/tartan/docs/adr");
    assert_eq!(doc["root"]["selected"], "7");

    let page = component
        .render(
            CallEnvironment {
                config: r#"{"path":"docs/decisions","requireOwner":false}"#.into(),
                ..env()
            },
            &tab.renderer,
            &context,
            "{}",
        )
        .await?;
    let doc: Value = serde_json::from_str(&page.result.expect("configured page"))?;
    assert_eq!(
        doc["root"]["paths"],
        serde_json::json!(["projects/tartan/docs/decisions"])
    );
    assert_eq!(doc["root"]["requireOwner"], false);
    Ok(())
}
