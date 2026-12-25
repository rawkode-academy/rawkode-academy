//! Public, non-authoritative observations. Never use these for authorization.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// Operator opt-in for this process. Unset, malformed and non-Unicode
/// values all preserve legacy behavior. Changing the mode requires a restart.
pub fn enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| configured(std::env::var("TARTAN_AGENT_NOTES").ok().as_deref()))
}

fn configured(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Forge-managed notes namespace.
pub const REF: &str = "refs/notes/tartan/agent";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// One authenticated event or a reviewed historical import.
pub struct Observation {
    /// Either push_tip or pull_open.
    pub kind: String,
    /// Host push sequence or repository pull number.
    pub id: u64,
    /// Gateway observation time or opening time in Unix milliseconds.
    pub at_ms: i64,
    /// MCP OAuth or a historical agent label.
    pub source: String,
    /// Reviewed public product name, when known.
    pub client: Option<String>,
    /// Optional self-reported numeric release.
    pub version: Option<String>,
}

/// Only publish known product names. Arbitrary strings may contain credentials.
pub fn product(name: &str) -> bool {
    matches!(
        name,
        "codex" | "claude-code" | "cursor" | "gemini-cli" | "ChatGPT"
    )
}

/// Accept only bounded dotted numeric versions.
pub fn release(v: &str) -> bool {
    v.len() <= 19
        && (2..=4).contains(&v.split('.').count())
        && v.split('.')
            .all(|part| (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()))
}

impl Observation {
    fn valid(&self) -> bool {
        self.id > 0
            && self.id <= i64::MAX as u64
            && self.at_ms > 0
            && matches!(self.kind.as_str(), "push_tip" | "pull_open")
            && (self.source == "mcp_oauth"
                || (self.source == "legacy_agent"
                    && self.kind == "pull_open"
                    && self.version.is_none()))
            && self.client.as_deref().is_none_or(product)
            && self
                .version
                .as_deref()
                .is_none_or(|v| self.client.is_some() && release(v))
    }
}

/// Carry a bounded claim through the same trusted forwarding channel as the
/// trust marker. Only the host's committed ref event provides the observation id.
pub fn split_marker(pusher: &str, seq: u64) -> (&str, Option<Observation>) {
    parse_marker(pusher, seq, enabled())
}

fn parse_marker(pusher: &str, seq: u64, capture: bool) -> (&str, Option<Observation>) {
    let Some((account, marker)) = pusher.rsplit_once(";mcp=") else {
        return (pusher, None);
    };
    // A delayed event may cross a rollback. Preserve the account and CI
    // trust suffix without capturing the product when disabled.
    if !capture {
        return (account, None);
    }
    let mut fields = marker.split(',');
    let event = Observation {
        kind: "push_tip".into(),
        id: seq,
        at_ms: fields
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or_default(),
        source: "mcp_oauth".into(),
        client: fields.next().filter(|s| !s.is_empty()).map(str::to_owned),
        version: fields.next().filter(|s| !s.is_empty()).map(str::to_owned),
    };
    (
        account,
        (fields.next().is_none() && event.valid()).then_some(event),
    )
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// Versioned document attached to one exact commit.
pub struct Note {
    schema: u8,
    commit: String,
    /// Unique observations ordered by kind and identifier.
    pub events: Vec<Observation>,
}

impl Note {
    /// Select the opening for one pull on this commit. An empty label is
    /// an observed agent whose product is unknown.
    pub fn opening_client(&self, number: u32) -> Option<String> {
        self.events
            .iter()
            .find(|e| e.kind == "pull_open" && e.id == u64::from(number))
            .map(|e| e.client.clone().unwrap_or_default())
    }

    /// Validate the schema and target before reading or updating a note.
    pub fn decode(sha: &str, data: Option<&[u8]>) -> Result<Self> {
        ensure!(
            sha.len() == 40
                && sha
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "invalid note target"
        );
        let Some(data) = data else {
            return Ok(Self {
                schema: 1,
                commit: sha.to_owned(),
                events: vec![],
            });
        };
        ensure!(data.len() <= 262144, "oversize note");
        let note: Self = serde_json::from_slice(data)?;
        ensure!(
            note.schema == 1
                && note.commit == sha
                && !note.events.is_empty()
                && note.events.iter().all(Observation::valid)
                && note
                    .events
                    .windows(2)
                    .all(|p| (&p[0].kind, p[0].id) < (&p[1].kind, p[1].id)),
            "invalid note"
        );
        Ok(note)
    }

    /// Return the updated document or None for an identical replay.
    pub fn append(&mut self, event: &Observation) -> Result<Option<Vec<u8>>> {
        ensure!(event.valid(), "invalid observation");
        match self
            .events
            .binary_search_by(|e| (&e.kind, e.id).cmp(&(&event.kind, event.id)))
        {
            Ok(i) => {
                ensure!(self.events[i] == *event, "conflicting observation");
                return Ok(None);
            }
            Err(i) => self.events.insert(i, event.clone()),
        }
        let bytes = serde_json::to_vec(self)?;
        ensure!(bytes.len() < 262144, "note full");
        Ok(Some(bytes))
    }
}

/// Host-only metadata on a direct, authenticated MCP pull opening.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct McpOpening {
    /// Reviewed self-reported product, if available.
    pub client: Option<String>,
    /// Reviewed numeric release.
    pub version: Option<String>,
}

impl McpOpening {
    /// A replay may return a different head or come from a different client.
    /// Legacy replies without a creation flag provide no opening evidence.
    pub fn event<'a>(
        &self,
        reply: &'a serde_json::Value,
    ) -> Result<Option<(&'a str, Observation)>> {
        let pull = &reply["pull"];
        if reply["created"] != true || !pull["source"].is_null() {
            return Ok(None);
        }
        let sha = pull["head_sha"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("missing opening SHA"))?;
        Note::decode(sha, None)?;
        let event = Observation {
            kind: "pull_open".into(),
            id: pull["number"].as_u64().unwrap_or_default(),
            at_ms: pull["created_ms"].as_i64().unwrap_or_default(),
            source: "mcp_oauth".into(),
            client: self.client.clone(),
            version: self.version.clone(),
        };
        ensure!(event.valid(), "invalid opening observation");
        Ok(Some((sha, event)))
    }
}

/// Publish the exact event staged by the installation's opening transaction.
pub async fn record_opening(location: &str, sha: &str, event: &Observation) -> Result<()> {
    ensure!(enabled(), "agent notes disabled");
    let (owner, name) = location
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("no Git host location"))?;
    ensure!(
        event.kind == "pull_open" && event.valid(),
        "invalid opening"
    );
    crate::services::services()?
        .branch_updater
        .provenance(owner, name, sha, Some(event))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activation_is_explicit() {
        for value in [None, Some(""), Some("0"), Some("true"), Some("1 ")] {
            assert!(!configured(value));
        }
        assert!(configured(Some("1")));
    }

    #[test]
    fn preserve_account_and_distinct_events() -> Result<()> {
        let marked = "alice;untrusted;mcp=123,codex,1.2";
        let (legacy, ignored) = parse_marker(marked, 7, false);
        assert_eq!(crate::walgit::read_pusher(legacy), ("alice", false));
        assert!(ignored.is_none());
        let (account, first) = parse_marker(marked, 7, true);
        assert_eq!(crate::walgit::read_pusher(account), ("alice", false));
        let first = first.expect("a valid push marker must yield an observation");
        let sha = "a".repeat(40);
        let mut note = Note::decode(&sha, None)?;
        let bytes = note
            .append(&first)?
            .expect("the first event must create a note");
        assert!(Note::decode(&"b".repeat(40), Some(&bytes)).is_err());
        let mut note = Note::decode(&sha, Some(&bytes))?;
        assert!(note.append(&first)?.is_none());
        assert!(
            note.append(&Observation {
                at_ms: 99,
                ..first.clone()
            })
            .is_err()
        );
        note.append(&Observation {
            id: 8,
            ..first.clone()
        })?;
        note.append(&Observation {
            kind: "pull_open".into(),
            ..first
        })?;
        assert_eq!(note.events.len(), 3);
        assert!(
            parse_marker("alice;mcp=123,token:private,", 7, true)
                .1
                .is_none()
        );
        Ok(())
    }
}
