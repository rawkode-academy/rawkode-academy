//! The minimal Pulls record used by the public `review` tool.
use serde::{Deserialize, Serialize};
use tartan_ext::serde_json::{self, Value, json};
use tartan_ext::{Error, calls::Read};

pub(super) struct Request(u32);

impl Request {
    pub(super) fn new(number: &Value) -> Result<Self, Error> {
        number
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
            .map(Self)
            .ok_or_else(|| Error::invalid("a positive pull request number is required"))
    }
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum State {
    Draft,
    Open,
    Merging,
    Merged,
    Closed,
}

#[derive(Deserialize)]
pub(super) struct Summary {
    number: u32,
    title: String,
    state: State,
    head: String,
    base_sha: String,
    head_sha: String,
    merged_sha: Option<String>,
}

impl Read for Request {
    type Output = Summary;
    const EXTENSION: &'static str = super::PULLS;
    const TOOL: &'static str = "get";
    const CONTRACT: &'static str = "summary_v1";

    fn arguments(&self) -> Value {
        json!({"number": self.0})
    }

    fn decode(&self, value: Value) -> Option<Summary> {
        let pull: Summary = serde_json::from_value(value).ok()?;
        let valid_sha = |sha: &str| {
            matches!(sha.len(), 40 | 64)
                && sha.len() == pull.base_sha.len()
                && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                && sha.bytes().any(|b| b != b'0')
        };
        let valid_text = |s: &str, limit| {
            !s.trim().is_empty() && s.len() <= limit && !s.chars().any(char::is_control)
        };
        // A remote branch can still be awaiting its first fetch.
        (pull.number == self.0
            && valid_text(&pull.title, 256)
            && valid_text(&pull.head, 1024)
            && valid_sha(&pull.base_sha)
            && (pull.head_sha.is_empty() || valid_sha(&pull.head_sha))
            && (pull.state == State::Merged) == pull.merged_sha.is_some()
            && pull.merged_sha.as_deref().is_none_or(valid_sha))
        .then_some(pull)
    }

    fn legacy(&self, mut reply: Value) -> Option<Summary> {
        reply.get("history")?.as_array()?;
        self.decode(reply.get_mut("pull")?.take())
    }
}

impl Summary {
    pub(super) fn review(self) -> Value {
        json!({
            "title": self.title,
            "state": self.state,
            "ref": self.head,
            "base": self.base_sha,
            "head": self.merged_sha.unwrap_or(self.head_sha),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_ext::calls::decode_read;

    fn draft() -> Value {
        json!({
            "number":188, "title":"Select tests", "state":"draft", "head":"feat/ci-select",
            "base_sha":"dcc3cf35b3d171def629c766ab90712165216a79",
            "head_sha":"518ed4deefc83929c2b8e934fd736d0b9aec2a5b"
        })
    }

    fn wire(value: &Value) -> String {
        json!({"contract":"summary_v1","value":value}).to_string()
    }

    #[test]
    fn the_declared_read_matches_the_sdk_and_legacy_comparison() {
        let manifest: Value =
            serde_json::from_str(include_str!("../tartan.json")).expect("manifest");
        let contract = &manifest["readContracts"][0];
        assert_eq!(contract["extension"], Request::EXTENSION);
        assert_eq!(contract["tool"], Request::TOOL);
        assert_eq!(contract["name"], Request::CONTRACT);
        let merged = json!({
            "number":162, "title":"Test selection", "state":"merged", "head":"docs/pipeline-path-lists",
            "base_sha":"971f474122f550e757751ec4305d4177a63cff84",
            "head_sha":"3b1d8317b495e04ccb2c10697771e4b98ddcc830",
            "merged_sha":"48e99e1e1f0a79de75023fa8f81c751800a57c53"
        });
        for (pull, expected) in [
            (merged, "48e99e1e1f0a79de75023fa8f81c751800a57c53"),
            (draft(), "518ed4deefc83929c2b8e934fd736d0b9aec2a5b"),
        ] {
            let request = Request::new(&pull["number"]).expect("request");
            assert_eq!(request.arguments(), json!({"number":pull["number"]}));
            let legacy =
                json!({"pull":pull, "history":[], "checks":[{"private":"hidden"}]}).to_string();
            for reply in [wire(&pull), legacy] {
                let actual = decode_read(&request, &reply)
                    .expect("known response")
                    .review();
                assert_eq!(
                    actual,
                    json!({"title":pull["title"],"state":pull["state"],"ref":pull["head"],"base":pull["base_sha"],"head":expected})
                );
            }
        }
    }

    #[test]
    fn malformed_and_mismatched_records_fail_closed_in_both_formats() {
        for bad in [json!(0), json!(-1), json!(4294967296u64), json!("188")] {
            assert!(Request::new(&bad).is_err());
        }
        let request = Request(188);
        for (key, bad) in [
            ("number", json!(162)),
            ("state", json!("unknown")),
            ("state", json!("merged")),
            ("title", json!(null)),
            ("title", json!("x".repeat(257))),
            ("head", json!("bad\nref")),
            ("head_sha", json!("0".repeat(40))),
            ("head_sha", json!("a".repeat(64))),
            ("base_sha", json!("abc")),
            ("merged_sha", json!("a".repeat(40))),
        ] {
            let mut value = draft();
            value[key] = bad;
            for body in [wire(&value), json!({"pull":value,"history":[]}).to_string()] {
                assert!(
                    decode_read(&request, &body).is_err(),
                    "accepted malformed {key}"
                );
            }
        }
        let future = json!({"contract":"summary_v2","pull":draft(),"history":[]});
        for bad in [
            future.to_string(),
            json!({"pull":draft()}).to_string(),
            "bad json".into(),
            json!({"contract":"summary_v1","value":draft(),"extra":"x".repeat(8192)}).to_string(),
            json!({"pull":draft(),"history":["x".repeat(256*1024)]}).to_string(),
        ] {
            assert!(decode_read(&request, &bad).is_err());
        }
    }

    #[test]
    fn a_pending_remote_keeps_its_empty_tip() {
        let mut value = draft();
        value["head_sha"] = json!("");
        let got = decode_read(&Request(188), &wire(&value)).expect("pending fetch");
        assert_eq!(got.review()["head"], "");
    }
}
