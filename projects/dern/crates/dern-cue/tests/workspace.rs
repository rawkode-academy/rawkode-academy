//! Pull and push against the in-memory network with real CUE evaluation.

use std::sync::Arc;

use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
use dern_core::item::ItemType;
use dern_core::nsid;
use dern_core::ports::SystemClock;
use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
use dern_core::vault::VaultRef;
use dern_cue::{CueEvaluator, PullOutcome, PushOutcome, Workspace, core_types};

#[tokio::test]
async fn pull_edit_push_and_detect_conflicts() {
    let net = MemoryNetwork::new();
    let client = net.client("did:plc:alice", "alice.test");
    let (laptop, _) = Engine::init_account(
        client.clone(),
        MemoryTrust::default(),
        SystemClock,
        "laptop",
    )
    .await
    .unwrap();
    let laptop = laptop.with_evaluator(Arc::new(CueEvaluator));
    let vault = VaultRef::parse(&format!(
        "at:space/did:plc:alice/{}/{PERSONAL_SKEY}",
        nsid::VAULT_SPACE
    ))
    .unwrap();
    laptop
        .put_config(&vault, core_types::module_with(&["Login"]).unwrap(), None)
        .await
        .unwrap();

    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::new(dir.path());
    assert_eq!(
        laptop_pull(&ws, &laptop).await,
        [PullOutcome::Created("personal".into())]
    );
    assert!(dir.path().join("personal/types.cue").exists());

    // Add a custom type locally and push it.
    std::fs::write(
        dir.path().join("personal/wifi.cue"),
        "package vault\n\n#Wifi: {ssid: string, password: string}\n",
    )
    .unwrap();
    assert!(matches!(
        ws.push(&laptop).await.unwrap()[..],
        [PushOutcome::Pushed(_, _)]
    ));
    laptop
        .put_item(
            &vault,
            ItemInput {
                name: "home".into(),
                kind: ItemType::parse("#Wifi").unwrap(),
                fields: [
                    ("ssid".into(), "dern".into()),
                    ("password".into(), "pw".into()),
                ]
                .into(),
                notes: None,
            },
        )
        .await
        .unwrap();

    // A push that would invalidate existing items is refused.
    std::fs::remove_file(dir.path().join("personal/wifi.cue")).unwrap();
    assert!(matches!(
        ws.push(&laptop).await.unwrap()[..],
        [PushOutcome::Failed(_, _)]
    ));

    // Someone else pushes; local edits now conflict on pull.
    let current = laptop.config(&vault).await.unwrap().unwrap();
    let mut theirs = current.module.clone();
    theirs.insert("extra.cue".into(), "package vault\n".into());
    laptop
        .put_config(&vault, theirs, Some(current.version))
        .await
        .unwrap();
    assert_eq!(
        laptop_pull(&ws, &laptop).await,
        [PullOutcome::Conflict("personal".into())]
    );
    assert_eq!(
        ws.pull(&laptop, true).await.unwrap(),
        [PullOutcome::Updated("personal".into())]
    );
    assert!(dir.path().join("personal/wifi.cue").exists());
    assert!(dir.path().join("personal/extra.cue").exists());

    // Corrupted non-UTF-8 local file must surface an error on pull rather than
    // silently falling back to an empty module.
    std::fs::write(dir.path().join("personal/bad.cue"), [0xff, 0xfe]).unwrap();
    assert!(ws.pull(&laptop, false).await.is_err());
}

async fn laptop_pull(
    ws: &Workspace,
    engine: &Engine<dern_core::ports::memory::MemoryClient, MemoryTrust, SystemClock>,
) -> Vec<PullOutcome> {
    ws.pull(engine, false).await.unwrap()
}
