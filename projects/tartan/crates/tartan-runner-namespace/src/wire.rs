//! Connect/JSON wire types for Namespace Compute (`ComputeService` and `CommandService`).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tartan_attempt_bootstrap::BootstrapEnvelope;

/// Label marking every compute instance created and owned by Tartan.
pub const LABEL_MANAGED: &str = "tartan.managed";
/// Label identifying the Tartan forge id that owns the instance. Namespace label names match
/// `^[a-z]([a-z0-9-.]*[a-z0-9])?$`, so no underscores.
pub const LABEL_FORGE_ID: &str = "tartan.forge-id";
/// Label identifying the immutable repository actor id.
pub const LABEL_REPO_ID: &str = "tartan.repo-id";
/// Label identifying the CI run id.
pub const LABEL_RUN_ID: &str = "tartan.run-id";
/// Label identifying the CI attempt id (used for idempotent `find_by_attempt` recovery).
pub const LABEL_ATTEMPT_ID: &str = "tartan.attempt-id";
/// Label identifying the Rivet placement pool owning the repository's `CiLedger` actor.
pub const LABEL_POOL: &str = "tartan.pool";

/// `documented_purpose` of every instance Tartan creates.
pub const DOCUMENTED_PURPOSE: &str = "Tartan CI attempt";

/// Labels (`namespace.stdlib.Label`) travel as a list of `{name, value}`; Tartan keeps them as a
/// map. Reading also accepts a map, for older fakes.
pub mod label_list {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct Label {
        name: String,
        #[serde(default)]
        value: String,
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Labels {
        List(Vec<Label>),
        Map(BTreeMap<String, String>),
    }

    /// Writes `labels` as `[{name, value}]`.
    pub fn serialize<S: Serializer>(
        labels: &BTreeMap<String, String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        labels
            .iter()
            .map(|(name, value)| Label {
                name: name.clone(),
                value: value.clone(),
            })
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    /// Reads `[{name, value}]` (or a map) into a map.
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<String, String>, D::Error> {
        Ok(match Option::<Labels>::deserialize(deserializer)? {
            None => BTreeMap::new(),
            Some(Labels::Map(map)) => map,
            Some(Labels::List(list)) => list.into_iter().map(|l| (l.name, l.value)).collect(),
        })
    }
}

/// Proto3 `bytes` fields travel as base64 in JSON; this reads them as UTF-8 text (lossily).
mod bytes_text {
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(text: &str, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(text))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let raw = Option::<String>::deserialize(deserializer)?.unwrap_or_default();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(raw.trim())
            .map_err(serde::de::Error::custom)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

/// Connect/JSON RPC path for `ComputeService/CreateInstance`.
pub const RPC_CREATE_INSTANCE: &str =
    "/namespace.cloud.compute.v1beta.ComputeService/CreateInstance";
/// Connect/JSON RPC path for `ComputeService/WaitInstanceSync`.
pub const RPC_WAIT_INSTANCE_SYNC: &str =
    "/namespace.cloud.compute.v1beta.ComputeService/WaitInstanceSync";
/// Connect/JSON RPC path for `ComputeService/DescribeInstance`.
pub const RPC_DESCRIBE_INSTANCE: &str =
    "/namespace.cloud.compute.v1beta.ComputeService/DescribeInstance";
/// Connect/JSON RPC path for `ComputeService/ListInstances`.
pub const RPC_LIST_INSTANCES: &str = "/namespace.cloud.compute.v1beta.ComputeService/ListInstances";
/// Connect/JSON RPC path for `ComputeService/DestroyInstance`.
pub const RPC_DESTROY_INSTANCE: &str =
    "/namespace.cloud.compute.v1beta.ComputeService/DestroyInstance";
/// Connect/JSON RPC path for `CommandService/RunCommandSync`.
pub const RPC_RUN_COMMAND_SYNC: &str =
    "/namespace.cloud.compute.v1beta.CommandService/RunCommandSync";

/// Compute instance hardware shape requested from Namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceShape {
    /// Guest operating system (default `"linux"`).
    pub os: String,
    /// CPU architecture (default `"amd64"`).
    pub machine_arch: String,
    /// Virtual CPU count (default `4`).
    pub virtual_cpu: u32,
    /// Memory in MiB (default `8192`).
    pub memory_megabytes: u32,
}

impl Default for InstanceShape {
    fn default() -> Self {
        Self {
            os: "linux".to_owned(),
            machine_arch: "amd64".to_owned(),
            virtual_cpu: 4,
            memory_megabytes: 8192,
        }
    }
}

/// Request payload for `ComputeService/CreateInstance`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateInstancePayload {
    /// Requested VM shape.
    pub shape: InstanceShape,
    /// What the instance is for, shown in Namespace's dashboard.
    pub documented_purpose: String,
    /// Cloud-enforced hard TTL deadline (RFC3339).
    pub deadline: String,
    /// Key-value labels attached to the instance.
    #[serde(with = "label_list")]
    pub labels: BTreeMap<String, String>,
    /// Outbound egress policy (`BLOCK` by default with explicit `ALLOW` rules).
    pub network_policy: NetworkPolicyPayload,
    /// Ephemeral container workloads (digest-pinned, no shared writable cache volumes, no secret env).
    pub containers: Vec<ContainerSpecPayload>,
}

/// Network policy applied to an ephemeral runner instance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicyPayload {
    /// Egress policy.
    pub egress: EgressPolicyPayload,
}

/// Outbound egress policy (`mode: "BLOCK"` with explicit `ALLOW` domain rules).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressPolicyPayload {
    /// Default egress mode (`"BLOCK"`).
    pub mode: String,
    /// Explicit allowlist rules.
    pub rules: Vec<EgressRulePayload>,
}

/// Single egress rule (`EgressPolicySpec.Rule`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressRulePayload {
    /// Rule operation (`"ALLOW"`).
    pub op: String,
    /// The domains the rule applies to.
    pub matcher: EgressMatcherPayload,
}

/// Domains an egress rule matches (exact names, no ports).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EgressMatcherPayload {
    /// Exact domain names.
    pub match_domains: Vec<String>,
}

/// Ephemeral container definition inside `CreateInstancePayload`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerSpecPayload {
    /// Container name inside the VM.
    pub name: String,
    /// Digest-pinned image reference (`@sha256:...`).
    pub image_ref: String,
    /// Container entrypoint override, if any.
    #[serde(rename = "entrypoint", default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// Non-secret container arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Explicitly empty volume list (no writable shared cache volumes).
    pub volumes: Vec<String>,
    /// Explicitly empty environment (no Namespace/OIDC/Tartan tokens or secrets).
    pub env_vars: Vec<EnvVarPayload>,
    /// `ContainerRequest.privileged`: lifts the container's seccomp profile so an unprivileged
    /// task can create the user namespace rootless BuildKit needs. The VM runs this one attempt.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub privileged: bool,
}

/// `namespace.cloud.compute.v1beta.EnvironmentVariable`: one variable of a container or
/// command. Namespace ignores fields it does not know, so the name must be exactly this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvVarPayload {
    /// Variable name.
    pub name: String,
    /// Variable value.
    pub value: String,
}

impl EnvVarPayload {
    /// The variables of `env`, in name order.
    #[must_use]
    pub fn list(env: BTreeMap<String, String>) -> Vec<Self> {
        env.into_iter()
            .map(|(name, value)| Self { name, value })
            .collect()
    }
}

/// Metadata describing one Namespace compute instance.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceMetadata {
    /// Namespace instance identifier.
    #[serde(alias = "instanceId", default)]
    pub instance_id: String,
    /// Creation timestamp (RFC3339).
    #[serde(alias = "createdAt", default)]
    pub created_at: Option<String>,
    /// Cloud-enforced deadline (RFC3339).
    #[serde(default)]
    pub deadline: Option<String>,
    /// Instance lifecycle status (`CREATING`, `RUNNING`, `READY`, `DESTROYED`, `EXPIRED`, `FAILED`, ...).
    #[serde(default)]
    pub status: Option<String>,
    /// Attached labels.
    #[serde(default, with = "label_list")]
    pub labels: BTreeMap<String, String>,
    /// Optional structured bootstrap envelope returned directly by the container runtime.
    #[serde(alias = "bootstrapEnvelope", default)]
    pub bootstrap_envelope: Option<BootstrapEnvelope>,
    /// Optional raw stdout captured from the runner container on exit.
    #[serde(default)]
    pub stdout: Option<String>,
    /// Optional exit code reported directly on instance metadata.
    #[serde(alias = "exitCode", default)]
    pub exit_code: Option<i32>,
    /// Optional termination reason / error detail.
    #[serde(alias = "terminationReason", default)]
    pub termination_reason: Option<String>,
}

/// Response payload for `ComputeService/CreateInstance` and `DescribeInstance`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceResponse {
    /// Nested metadata object (`{ "metadata": { ... } }`).
    #[serde(default)]
    pub metadata: Option<InstanceMetadata>,
    /// Extended metadata from `CreateInstance` / `DescribeInstance` (endpoints, credentials).
    #[serde(alias = "extendedMetadata", default)]
    pub extended_metadata: Option<InstanceExtendedMetadata>,
    /// Flat `instance_id` fallback if the endpoint returns top-level fields.
    #[serde(alias = "instanceId", default)]
    pub instance_id: Option<String>,
    /// Flat `status` fallback.
    #[serde(default)]
    pub status: Option<String>,
    /// Flat `created_at` fallback.
    #[serde(alias = "createdAt", default)]
    pub created_at: Option<String>,
    /// Flat `deadline` fallback.
    #[serde(default)]
    pub deadline: Option<String>,
    /// Flat `labels` fallback.
    #[serde(default, with = "label_list")]
    pub labels: BTreeMap<String, String>,
    /// Flat `bootstrap_envelope` fallback.
    #[serde(alias = "bootstrapEnvelope", default)]
    pub bootstrap_envelope: Option<BootstrapEnvelope>,
    /// Flat `stdout` fallback.
    #[serde(default)]
    pub stdout: Option<String>,
    /// Flat `exit_code` fallback.
    #[serde(alias = "exitCode", default)]
    pub exit_code: Option<i32>,
    /// Flat `termination_reason` fallback.
    #[serde(alias = "terminationReason", default)]
    pub termination_reason: Option<String>,
    /// Why Namespace stopped the instance (`DescribeInstance` only, usually one entry).
    #[serde(alias = "shutdownReasons", default)]
    pub shutdown_reasons: Vec<ShutdownReason>,
}

/// `DescribeInstanceResponse.ShutdownReason`: one cause of an instance's end.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShutdownReason {
    /// Exit code of the container that ended the instance, `0` when it was something else.
    #[serde(alias = "errorCode", default)]
    pub error_code: i32,
    /// Namespace's own words.
    #[serde(alias = "errorMessage", default)]
    pub error_message: String,
    /// Why the container failed, e.g. that it ran out of memory.
    #[serde(alias = "containerFailedReason", default)]
    pub container_failed_reason: String,
}

impl std::fmt::Display for ShutdownReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words: Vec<String> = [&self.container_failed_reason, &self.error_message]
            .into_iter()
            .map(|part| public_words(part))
            .filter(|part| !part.is_empty())
            .collect();
        match (words.is_empty(), self.error_code) {
            (true, 0) => f.write_str("no reason given"),
            (true, code) => write!(f, "exit code {code}"),
            (false, 0) => f.write_str(&words.join(": ")),
            (false, code) => write!(f, "{} (exit code {code})", words.join(": ")),
        }
    }
}

impl InstanceResponse {
    /// Base URL of the `CommandService` for this instance. Namespace places an instance in a
    /// cluster (e.g. `ord4`) whose command service is not reachable through the regional
    /// endpoint used for `ComputeService`.
    pub fn command_service_endpoint(&self) -> Option<String> {
        let raw = self
            .extended_metadata
            .as_ref()?
            .command_service_endpoint
            .as_deref()?
            .trim()
            .trim_end_matches('/');
        if raw.is_empty() {
            return None;
        }
        if raw.starts_with("https://") || raw.starts_with("http://") {
            Some(raw.to_owned())
        } else {
            Some(format!("https://{raw}"))
        }
    }

    /// Normalizes either nested `metadata` or top-level fields into [`InstanceMetadata`].
    ///
    /// Namespace says why an instance ended beside its metadata, in `shutdown_reasons`: they
    /// become the termination reason unless the metadata has its own.
    pub fn into_metadata(self) -> InstanceMetadata {
        let shutdown_reason = (!self.shutdown_reasons.is_empty()).then(|| {
            let reasons: Vec<String> = self
                .shutdown_reasons
                .iter()
                .map(ToString::to_string)
                .collect();
            format!("the build machine stopped: {}", reasons.join("; "))
        });
        if let Some(mut meta) = self.metadata {
            meta.termination_reason = meta.termination_reason.or(shutdown_reason);
            return meta;
        }
        InstanceMetadata {
            instance_id: self.instance_id.unwrap_or_default(),
            created_at: self.created_at,
            deadline: self.deadline,
            status: self.status,
            labels: self.labels,
            bootstrap_envelope: self.bootstrap_envelope,
            stdout: self.stdout,
            exit_code: self.exit_code,
            termination_reason: self.termination_reason.or(shutdown_reason),
        }
    }
}

/// Namespace's text as anyone who can read the repository may see it: at most 40 words, without
/// the ones that could carry a credential (addresses, assignments, and long strings).
fn public_words(text: &str) -> String {
    text.split_whitespace()
        .take(40)
        .map(|word| {
            let plain = word.len() <= 32 && !word.contains("://") && !word.contains(['=', '@']);
            if plain { word } else { "[hidden]" }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `InstanceExtendedMetadata` (only the fields Tartan uses).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceExtendedMetadata {
    /// Regional API endpoint for the `CommandService` that can reach this instance.
    #[serde(alias = "commandServiceEndpoint", default)]
    pub command_service_endpoint: Option<String>,
}

/// Request payload for `ComputeService/ListInstances`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListInstancesPayload {
    /// Label filters (`tartan.managed`, `tartan.forge-id`, optional `tartan.attempt-id`).
    pub label_filter: Vec<LabelFilterEntry>,
    /// Opaque pagination cursor returned by a previous `ListInstances` call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pagination_cursor: Option<String>,
}

/// One `namespace.stdlib.LabelFilterEntry`. Namespace ignores an entry without `op`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelFilterEntry {
    /// Label name.
    pub name: String,
    /// Label value.
    #[serde(default)]
    pub value: String,
    /// `EQUAL`, `NOT_EQUAL` or `EXIST`.
    pub op: String,
}

impl ListInstancesPayload {
    /// Filters for instances whose labels equal every pair of `labels`.
    pub fn equal(labels: &[(&str, &str)]) -> Self {
        Self {
            label_filter: labels
                .iter()
                .map(|(name, value)| LabelFilterEntry {
                    name: (*name).to_owned(),
                    value: (*value).to_owned(),
                    op: "EQUAL".to_owned(),
                })
                .collect(),
            pagination_cursor: None,
        }
    }
}

/// Response payload for `ComputeService/ListInstances`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListInstancesResponse {
    /// Matching instances.
    #[serde(default)]
    pub instances: Vec<InstanceMetadata>,
    /// Opaque pagination cursor for fetching the next page, if any.
    #[serde(alias = "paginationCursor", default)]
    pub pagination_cursor: Option<String>,
}

/// Request payload for `ComputeService/DescribeInstance`, `WaitInstanceSync`, and `DestroyInstance`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceIdPayload {
    /// Target Namespace instance identifier.
    pub instance_id: String,
}

/// Request payload for `CommandService/RunCommandSync`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCommandSyncPayload {
    /// Target Namespace instance identifier.
    pub instance_id: String,
    /// Target container name inside the instance; empty runs the command on the VM itself.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub target_container_name: String,
    /// Command executable + arguments.
    pub command: CommandPayload,
}

/// `namespace.cloud.compute.v1beta.Command`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandPayload {
    /// Executable and arguments.
    pub command: Vec<String>,
    /// Per-command environment variables (e.g. ephemeral registry grant, never passed in CLI
    /// argv). Namespace's field is `env_vars`; an unknown name is silently ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_vars: Vec<EnvVarPayload>,
}

/// Response payload for `CommandService/RunCommandSync`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunCommandSyncResponse {
    /// Command exit code.
    #[serde(alias = "exitCode", default)]
    pub exit_code: i32,
    /// Captured command stdout (contains single-line JSON [`BootstrapEnvelope`]); base64 on the
    /// wire (proto `bytes`).
    #[serde(default, with = "bytes_text")]
    pub stdout: String,
    /// Captured command stderr; base64 on the wire.
    #[serde(default, with = "bytes_text")]
    pub stderr: String,
}

/// Connect/JSON error response body.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct ConnectErrorBody {
    /// Connect error code (e.g. `"not_found"`, `"unauthenticated"`, `"resource_exhausted"`).
    #[serde(default)]
    pub code: Option<String>,
    /// Human-readable error message.
    #[serde(default)]
    pub message: Option<String>,
}

/// Formats a Unix millisecond timestamp as an RFC3339 UTC string.
pub fn format_rfc3339_ms(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

/// Parses an RFC3339 timestamp string into Unix milliseconds.
pub fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::InstanceResponse;

    fn termination_reason(response: serde_json::Value) -> Option<String> {
        serde_json::from_value::<InstanceResponse>(response)
            .expect("an instance response")
            .into_metadata()
            .termination_reason
    }

    #[test]
    fn a_stopped_instance_keeps_the_reason_namespace_gives() {
        assert_eq!(
            termination_reason(serde_json::json!({
                "metadata": { "instanceId": "i1", "status": "DESTROYED" },
                "shutdownReasons": [
                    { "errorCode": 137, "containerFailedReason": "OOMKilled" },
                    { "errorMessage": "deadline reached" },
                ],
            }))
            .as_deref(),
            Some("the build machine stopped: OOMKilled (exit code 137); deadline reached")
        );
        assert_eq!(
            termination_reason(serde_json::json!({
                "metadata": { "instanceId": "i1", "status": "DESTROYED" },
            })),
            None
        );
    }

    #[test]
    fn a_shown_reason_carries_no_credentials() {
        let token = format!("eyJ{}", "a".repeat(60));
        let reason = termination_reason(serde_json::json!({
            "metadata": { "instanceId": "i1", "status": "DESTROYED" },
            "shutdownReasons": [{
                "errorMessage": format!("pull https://user:pw@nscr.io/x?sig=abc key=abc {token} failed"),
            }],
        }));
        assert_eq!(
            reason.as_deref(),
            Some("the build machine stopped: pull [hidden] [hidden] [hidden] failed")
        );
    }
}
