//! What a new branch's signature check looks at: the commits the branch adds, unless the signing
//! rule covers it.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`.

mod common;

use std::time::{Duration, Instant};

use common::DEADLINE;
use common::signed::World;

/// The `ref.signatures.checked` event of `ref_name`'s update to `new`: the listed objects and
/// whether the walk was cut short.
async fn listed(world: &World, ref_name: &str, new: &str) -> (Vec<String>, bool) {
    let start = Instant::now();
    loop {
        let found = world.events().await.into_iter().rev().find(|(kind, data)| {
            kind == "ref.signatures.checked" && data["ref_name"] == ref_name && data["new"] == new
        });
        if let Some((_, data)) = found {
            let objects = data["objects"].as_array().expect("objects");
            let oids = objects
                .iter()
                .map(|object| object["oid"].as_str().expect("an oid").to_owned())
                .collect();
            return (oids, data["truncated"] == true);
        }
        assert!(start.elapsed() < DEADLINE, "{ref_name} at {new}");
        world.verify().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_branch_is_checked_for_the_commits_it_adds() {
    let world = World::start("signing-new-branch").await;
    let alice = world.alice.clone();

    // `main` has more history than one walk lists, and a rule for `release` only.
    let mut history = vec![world.unsigned(&[], "0")];
    for n in 1..1100 {
        let parent = history.last().expect("a commit").clone();
        history.push(world.unsigned(&[&parent], &n.to_string()));
    }
    let main = history.last().expect("a head").clone();
    world.configure(
        &main,
        &format!(
            "package tartan\nsigning: require: [{{refs: [\"refs/heads/release\"], signers: [{alice:?}]}}]\n"
        ),
    );
    world.push("refs/heads/main", None, &main).await;
    let (objects, truncated) = listed(&world, "refs/heads/main", &main).await;
    assert_eq!((objects.len(), truncated), (1000, true));
    world.handled(&main).await;
    assert_eq!(world.applied().await.as_deref(), Some(main.as_str()));

    // A branch from an older commit of `main` lists only its own commits.
    let first = world.unsigned(&[&history[1000]], "first");
    let second = world.unsigned(&[&first], "second");
    world.push("refs/heads/topic", None, &second).await;
    assert_eq!(
        listed(&world, "refs/heads/topic", &second).await,
        (vec![second.clone(), first.clone()], false)
    );
    assert_eq!(world.judged(&first).await["status"], "unsigned");
    // One on top of that branch lists what it adds to it, and one that adds nothing its tip.
    let third = world.unsigned(&[&second], "third");
    world.push("refs/heads/stacked", None, &third).await;
    assert_eq!(
        listed(&world, "refs/heads/stacked", &third).await,
        (vec![third.clone()], false)
    );
    world.push("refs/heads/same", None, &main).await;
    assert_eq!(
        listed(&world, "refs/heads/same", &main).await,
        (vec![main.clone()], false)
    );

    // A rebased branch does not list what `main` gained.
    let rebased = world.unsigned(&[&main], "rebased");
    world
        .push("refs/heads/topic", Some(&second), &rebased)
        .await;
    assert_eq!(
        listed(&world, "refs/heads/topic", &rebased).await,
        (vec![rebased.clone()], false)
    );

    // The rule judges everything on a ref it covers, whatever other branches hold.
    let signed = world
        .sign("alice.test", &alice, &[&second], "signed", true)
        .await;
    world.push("refs/heads/release", None, &signed.sha).await;
    let (objects, truncated) = listed(&world, "refs/heads/release", &signed.sha).await;
    assert_eq!((objects.len(), truncated), (1000, true));
    let (_, release) = world
        .forge
        .get("/-/api/tree/acme/api/-/signatures?ref=refs/heads/release")
        .await;
    assert_eq!(release["compliant"], false, "{release}");

    // While a branch's signer cannot be reached, a second branch at the same commit does not
    // count on it, and a re-check settles both once the first has given up.
    let late = world
        .sign("alice.test", &alice, &[&main], "late", true)
        .await;
    let on_late = world.unsigned(&[&late.sha], "on late");
    world.devnet().set_switches(|s| s.pds_offline = true).await;
    world.push("refs/heads/waits", None, &late.sha).await;
    world.push("refs/heads/also", None, &on_late).await;
    for _ in 0..8 {
        world.verify().await;
        world.forge.clock.advance(Duration::from_secs(10 * 60));
    }
    assert_eq!(
        listed(&world, "refs/heads/also", &on_late).await.0,
        vec![on_late.clone(), late.sha.clone()]
    );
    assert_eq!(world.judged(&late.sha).await["status"], "unverifiable");
    world.devnet().set_switches(|s| s.pds_offline = false).await;
    world
        .forge
        .ok(
            &format!(
                "/-/api/tree/acme/api/-/commits/{}/signature/recheck",
                late.sha
            ),
            serde_json::json!({}),
        )
        .await;
    assert_eq!(world.judged(&late.sha).await["status"], "verified");
    world.forge.stop().await;
}
