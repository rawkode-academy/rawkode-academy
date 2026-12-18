use serde::{Deserialize, Serialize};

/// One event: a state change recorded by the actor named by `source`, at position `seq` of that
/// actor's log. Events from one source are delivered in `seq` order; `(source, seq)` identifies an
/// event, so consumers deduplicate on it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// A ULID, unique across the forge.
    pub id: String,
    /// The actor that recorded the event: `forge`, `org:<id>` or `repo:<id>`.
    pub source: String,
    /// The event's position in its source's log, from 1.
    pub seq: u64,
    /// The event type, dot-separated, such as `ref.updated`.
    #[serde(rename = "type")]
    pub kind: String,
    /// When it was recorded, in milliseconds since the Unix epoch.
    pub at_ms: i64,
    /// The event's payload.
    pub data: serde_json::Value,
    /// Optional W3C Trace Context `traceparent` captured when the event was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
    /// Optional W3C Trace Context `tracestate` captured when the event was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracestate: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::Envelope;
    use serde_json::json;

    #[test]
    fn deserializes_legacy_envelope_without_trace_fields() {
        let legacy = json!({
            "id": "01hr0000000000000000000000",
            "source": "repo:r1",
            "seq": 7,
            "type": "ref.updated",
            "at_ms": 1_700_000_000_000_i64,
            "data": { "ref_name": "refs/heads/main" }
        });
        let decoded: Envelope = serde_json::from_value(legacy).expect("legacy envelope decodes");
        assert_eq!(decoded.seq, 7);
        assert_eq!(decoded.traceparent, None);
        assert_eq!(decoded.tracestate, None);

        // Omitted when None so legacy wire representation stays identical.
        let encoded = serde_json::to_value(&decoded).expect("encode");
        assert!(encoded.get("traceparent").is_none());
        assert!(encoded.get("tracestate").is_none());
    }

    #[test]
    fn round_trips_traceparent_and_tracestate() {
        let tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
        let envelope = Envelope {
            id: "01hr0000000000000000000001".to_owned(),
            source: "repo:r1".to_owned(),
            seq: 8,
            kind: "ref.updated".to_owned(),
            at_ms: 1_700_000_000_001,
            data: json!({}),
            traceparent: Some(tp.to_owned()),
            tracestate: Some("tartan=1".to_owned()),
        };
        let wire = serde_json::to_string(&envelope).expect("serialize");
        let decoded: Envelope = serde_json::from_str(&wire).expect("deserialize");
        assert_eq!(decoded, envelope);
    }
}
