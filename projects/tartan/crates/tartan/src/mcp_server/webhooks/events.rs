//! The allowlist shared by event discovery, subscription validation and delivery.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tartan_forge::{Envelope, NodePath};

use super::super::{RpcError, is_full_sha, is_run_id, is_valid_project, parse_repo_path};

const BRANCH: &str = "repository.default_branch.updated";
const PULL_CREATED: &str = "pull.created";
const PULL_UPDATED: &str = "pull.updated";
const RUN_CREATED: &str = "ci.run.created";
const COMPLETED: &str = "ci.attempt.completed";

const STATES: &[&str] = &["draft", "open", "merging", "merged", "closed"];
const OUTCOMES: &[&str] = &[
    "passed",
    "passed_no_work",
    "failed",
    "timed_out",
    "cancelled",
    "report_invalid",
    "infra_error",
];

/// Stored in sorted order so the exact same arguments always name the same subscription.
#[derive(Serialize, Deserialize)]
pub(super) struct Filter {
    pub name: String,
    pub repository: NodePath,
    fields: BTreeMap<String, Value>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Feed {
    Repository,
    Pulls,
    Builds,
}

struct Definition {
    name: &'static str,
    description: &'static str,
    fields: &'static [&'static str],
    feed: Feed,
}

const EVENTS: &[Definition] = &[
    Definition {
        name: BRANCH,
        description: "A commit became the tip of the repository's default branch (main).",
        fields: &[],
        feed: Feed::Repository,
    },
    Definition {
        name: PULL_CREATED,
        description: "A pull request was opened. Read its details with the Pull requests get tool.",
        fields: &["number", "head_sha", "state"],
        feed: Feed::Pulls,
    },
    Definition {
        name: PULL_UPDATED,
        description: "A pull request changed, including a new head commit or a state change.",
        fields: &["number", "head_sha", "state"],
        feed: Feed::Pulls,
    },
    Definition {
        name: RUN_CREATED,
        description: "A CI run was created. Requires builds.read.",
        fields: &["project", "run_id", "head_sha"],
        feed: Feed::Builds,
    },
    Definition {
        name: COMPLETED,
        description: "A CI run attempt finished, including reruns. Requires builds.read. Read details with Cuenv Build get.",
        fields: &["project", "run_id", "head_sha", "outcome"],
        feed: Feed::Builds,
    },
];

fn field(name: &str) -> Value {
    match name {
        "repository" => {
            let slug = "[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?";
            json!({"type":"string", "minLength":1, "maxLength":1024,
                "pattern": format!("^{slug}(/{slug})*$"),
                "description":"Repository path on this forge, including parent groups."})
        }
        "project" => json!({"type":"string", "pattern":"^[a-z0-9][a-z0-9._-]{0,99}$",
            "description":"Stable cuenv project name."}),
        "number" => json!({"type":"integer", "minimum":1, "maximum":u32::MAX}),
        "head_sha" | "commit" => json!({"type":"string","pattern":"^[a-f0-9]{40}([a-f0-9]{24})?$"}),
        "run_id" => json!({"type":"string","pattern":"^run_[0-9a-hjkmnp-tv-z]{26}$"}),
        "state" => json!({"type":"string","enum":STATES}),
        "outcome" => json!({"type":"string","enum":OUTCOMES}),
        _ => unreachable!("static event fields"),
    }
}

fn valid(name: &str, value: &Value) -> bool {
    match name {
        "number" => value
            .as_u64()
            .is_some_and(|n| n > 0 && n <= u64::from(u32::MAX)),
        "project" => value.as_str().is_some_and(is_valid_project),
        "head_sha" | "commit" => value.as_str().is_some_and(is_full_sha),
        "run_id" => value.as_str().is_some_and(is_run_id),
        "state" => value.as_str().is_some_and(|s| STATES.contains(&s)),
        "outcome" => value.as_str().is_some_and(|s| OUTCOMES.contains(&s)),
        _ => false,
    }
}

impl Definition {
    fn schema(&self) -> Value {
        let mut properties = json!({ "repository": field("repository") });
        for name in self.fields {
            properties[name] = field(name);
        }
        let input = json!({ "type": "object", "properties": properties, "required":["repository"],
            "additionalProperties":false });
        match self.feed {
            Feed::Repository => {
                properties["commit"] = field("commit");
                properties["ref"] = json!({"type":"string","const":"refs/heads/main"});
            }
            Feed::Pulls => {
                // An external pull can be open before its first fetch.
                properties["head_sha"]["type"] = json!(["string", "null"]);
            }
            Feed::Builds if self.name == COMPLETED => {
                properties["attempt"] = json!({"type":"integer","minimum":1});
            }
            Feed::Builds => {
                properties["state"] = json!({"type":"string","enum":["queued","superseded"]});
            }
        }
        let required: Vec<_> = properties.as_object().expect("properties").keys().collect();
        json!({
            "name":self.name, "description": self.description, "delivery":["webhook"],
            "inputSchema":input,
            "payloadSchema":{"type":"object","properties":properties,"required":required,
                "additionalProperties":false},
        })
    }
}

pub(super) fn definitions(builds: bool) -> impl Iterator<Item = Value> {
    EVENTS
        .iter()
        .filter(move |def| builds || def.feed != Feed::Builds)
        .map(Definition::schema)
}

impl Filter {
    pub fn parse(name: String, mut arguments: Map<String, Value>) -> Result<Self, RpcError> {
        let invalid = || RpcError::new(-32602, "Arguments do not match the event type");
        let def = EVENTS.iter().find(|def| def.name == name).ok_or_else(|| {
            RpcError::with_data(-32023, "Unknown event type", json!({"kind":"event"}))
        })?;
        let repository = arguments
            .remove("repository")
            .and_then(|r| parse_repo_path(r.as_str()?).ok())
            .ok_or_else(invalid)?;
        if !arguments
            .iter()
            .all(|(key, value)| def.fields.contains(&key.as_str()) && valid(key, value))
        {
            return Err(invalid());
        }
        Ok(Self {
            name,
            repository,
            fields: arguments.into_iter().collect(),
        })
    }

    pub fn feed(&self) -> Option<Feed> {
        EVENTS.iter().find(|d| d.name == self.name).map(|d| d.feed)
    }

    pub fn project(&self) -> Option<&str> {
        self.fields.get("project").and_then(Value::as_str)
    }

    /// Construct the public payload from scratch. Never forward a whole source event.
    pub fn data(&self, event: &Envelope) -> Option<Value> {
        let from = &event.data;
        let mut data = json!({"repository": self.repository.to_string()});
        match (self.name.as_str(), event.kind.as_str()) {
            (BRANCH, "ref.updated")
                if from["ref"] == "refs/heads/main"
                    && valid("commit", &from["commit"])
                    && !from["commit"].as_str()?.bytes().all(|b| b == b'0') =>
            {
                data["ref"] = from["ref"].clone();
                data["commit"] = from["commit"].clone();
            }
            (PULL_CREATED, "x.pulls.tartan.rawkode.academy.pull.created")
            | (PULL_UPDATED, "x.pulls.tartan.rawkode.academy.pull.updated")
                if valid("number", &from["number"]) && valid("state", &from["state"]) =>
            {
                data["number"] = from["number"].clone();
                data["state"] = from["state"].clone();
                data["head_sha"] = if from["head_sha"] == "" {
                    Value::Null
                } else if valid("head_sha", &from["head_sha"]) {
                    from["head_sha"].clone()
                } else {
                    return None;
                };
            }
            (RUN_CREATED, RUN_CREATED) | (COMPLETED, COMPLETED) => {
                for key in ["project", "run_id", "head_sha"] {
                    if !valid(key, &from[key]) {
                        return None;
                    }
                    data[key] = from[key].clone();
                }
                if self.name == COMPLETED {
                    if !valid("outcome", &from["outcome"]) || from["attempt"].as_u64()? == 0 {
                        return None;
                    }
                    data["outcome"] = from["outcome"].clone();
                    data["attempt"] = from["attempt"].clone();
                } else if matches!(from["outcome"].as_str()?, "queued" | "superseded") {
                    data["state"] = from["outcome"].clone();
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        self.fields
            .iter()
            .all(|(k, v)| &data[k] == v)
            .then_some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: &str = "run_01m9grwzpabn2ftstev9z0j6w4";

    fn filter(name: &str, mut fields: Value) -> Result<Filter, RpcError> {
        fields["repository"] = json!("acme/web");
        Filter::parse(name.to_owned(), fields.as_object().expect("object").clone())
    }

    fn event(kind: &str, data: Value) -> Envelope {
        Envelope {
            seq: 4,
            id: "event".into(),
            at_ms: 0,
            kind: kind.into(),
            data,
            source: "test".into(),
            traceparent: None,
            tracestate: None,
        }
    }

    #[test]
    fn only_advertised_filters_are_accepted() {
        assert_eq!(definitions(true).count(), 5);
        assert_eq!(definitions(false).count(), 3);
        for def in definitions(true) {
            assert_eq!(def["delivery"], json!(["webhook"]));
            assert_eq!(def["inputSchema"]["required"], json!(["repository"]));
            assert_eq!(def["inputSchema"]["additionalProperties"], false);
        }
        assert!(Filter::parse(BRANCH.into(), Map::new()).is_err());
        for (name, fields) in [
            ("repository.event", json!({})),
            (BRANCH, json!({"ref":"refs/heads/dev"})),
            (PULL_CREATED, json!({"number":0})),
            (PULL_UPDATED, json!({"number":"36"})),
            (PULL_UPDATED, json!({"state":"secret"})),
            (COMPLETED, json!({"head_sha":"a"})),
            (RUN_CREATED, json!({"outcome":"passed"})),
            (COMPLETED, json!({"project":"../other"})),
            (COMPLETED, json!({"run_id":"invalid"})),
            (COMPLETED, json!({"outcome":"unknown"})),
        ] {
            assert!(filter(name, fields).is_err(), "{name}");
        }
    }

    #[test]
    fn matches_typed_fields_without_forwarding_private_content() {
        let sha = "a".repeat(40);
        let pull = filter(
            PULL_UPDATED,
            json!({"number":36,"head_sha":sha,"state":"open"}),
        )
        .expect("pull");
        let mut updated = event(
            "x.pulls.tartan.rawkode.academy.pull.updated",
            json!({"number":36,"head_sha":sha,"state":"open","body":"private"}),
        );
        assert_eq!(
            pull.data(&updated),
            Some(json!({
                "repository":"acme/web","number":36,"head_sha":sha,"state":"open"
            }))
        );
        updated.data["number"] = json!(37);
        assert!(pull.data(&updated).is_none());
        updated.data["head_sha"] = json!("");
        let unfiltered = filter(PULL_UPDATED, json!({})).expect("pull");
        assert_eq!(
            unfiltered.data(&updated).expect("external pull")["head_sha"],
            Value::Null
        );
        let run = filter(
            COMPLETED,
            json!({"project":"app","run_id":RUN,"head_sha":sha,"outcome":"failed"}),
        )
        .expect("run");
        let mut done = event(
            COMPLETED,
            json!({
                "project":"app","run_id":RUN,"head_sha":sha,"outcome":"failed","attempt":2,
                "summary":"private","log":"private"
            }),
        );
        assert_eq!(
            run.data(&done),
            Some(json!({
                "repository":"acme/web","project":"app","run_id":RUN,"head_sha":sha,
                "outcome":"failed","attempt":2
            }))
        );
        for (key, mismatch) in [
            ("project", "site"),
            ("head_sha", &"b".repeat(40)),
            ("run_id", "run_01m9grwzpabn2ftstev9z0j6w5"),
            ("outcome", "passed"),
        ] {
            let value = done.data[key].take();
            done.data[key] = json!(mismatch);
            assert!(run.data(&done).is_none(), "{key}");
            done.data[key] = value;
        }
    }
}
