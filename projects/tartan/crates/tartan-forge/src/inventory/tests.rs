use super::*;
use serde_json::{Value, json};

fn inventory(value: Value) -> Inventory {
    serde_json::from_value(value).expect("valid inventory shape")
}

#[test]
fn preview_orders_ancestors_first_and_never_creates_twice() {
    let plan = Snapshot::default()
        .plan(&inventory(json!({
            "repositories":["service/db/api","service/web","cli"],
            "groups":["service/db","service"]
        })))
        .expect("tree");
    let order = plan
        .create
        .keys()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    assert_eq!(
        order,
        [
            "cli",
            "service",
            "service/db",
            "service/db/api",
            "service/web"
        ]
    );
}

#[test]
fn malformed_changes_cannot_be_partially_planned() {
    for settings in [
        json!({"repositories":[""]}),
        json!({"repositories":["foo//bar"]}),
        json!({"groups":["lib","lib"]}),
        json!({"groups":["app"],"repositories":["app"]}),
        json!({"repositories":["missing/parent"]}),
        json!({"repositories":["one","one/nested"]}),
        json!({"repositories":["one"],"placements":{"group/one":"gpu"}}),
        json!({"placements":{"repo/no-such-repo":"gpu"}}),
        json!({"groups":["one"],"placements":{"group/one":"Bad Pool"}}),
        json!({"groups":["one"],"placements":{"group/one":"gpu"},"reset_placements":["group/one"]}),
        json!({"groups":["one"],"subscribers":{"events":"x..y"}}),
        json!({"subscribers":{"bad/name":"*"}}),
        json!({"subscribers":{"audit":">"},"stop_subscribers":["audit"]}),
        json!({"stop_subscribers":["x","x"]}),
        json!({"reset_placements":["repo/a","repo/a"]}),
    ] {
        assert!(
            Snapshot::default()
                .plan(&inventory(settings.clone()))
                .is_err(),
            "{settings}"
        );
    }
}

#[test]
fn existing_parents_are_adopted_and_actual_pools_are_never_rewritten() {
    let mut state = Snapshot::default();
    for (name, kind) in [
        ("lib", NodeKind::Group),
        ("lib/net", NodeKind::Group),
        ("lib/net/api", NodeKind::Repo),
    ] {
        state.nodes.insert(
            name.parse().expect("path"),
            Node {
                id: name.into(),
                kind,
                pool: Some("old".into()),
            },
        );
    }
    let desired = inventory(json!({
        "repositories":["lib/net/api","lib/web"],
        "placements":{"group/lib":"root","group/lib/net":"closer"}
    }));
    let result = serde_json::to_value(state.plan(&desired).expect("valid")).expect("preview");
    assert_eq!(result["create"], json!({"lib/web":"repo"}));
    assert_eq!(
        result["fixed_pools"]["lib/net/api"],
        json!({"running":"old","for_new_actors":"closer"})
    );
    assert!(
        state
            .plan(&inventory(json!({"groups":["lib/net/api"]})))
            .is_err()
    );
}

#[test]
fn only_explicit_removals_drop_metadata_and_a_replay_is_empty() {
    let state = Snapshot {
        inventory: inventory(
            json!({"placements":{"repo/reserved":"dedicated"},"subscribers":{"audit":">"}}),
        ),
        ..Snapshot::default()
    };
    for request in [Inventory::default(), state.inventory.clone()] {
        let plan = state.plan(&request).expect("no changes");
        assert!(
            plan.create.is_empty()
                && plan.placements.is_empty()
                && plan.stop_subscribers.is_empty()
                && plan.subscribers.is_empty()
        );
    }
    let remove =
        inventory(json!({"reset_placements":["repo/reserved"],"stop_subscribers":["audit"]}));
    let plan = state.plan(&remove).expect("drop rules");
    assert_eq!(plan.placements["repo/reserved"], None);
    assert_eq!(plan.stop_subscribers.len(), 1);
    let replay = Snapshot::default().plan(&remove).expect("already stopped");
    assert!(replay.placements.is_empty() && replay.stop_subscribers.is_empty());
}
