//! [`NamespaceRunnerBackend`] implementing [`tartan_forge::ci::RunnerBackend`] against
//! Namespace Compute (`ComputeService` and `CommandService`) over HTTPS Connect/JSON.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tartan_attempt_bootstrap::{
    BaseCompareMode, BootstrapEnvelope, BootstrapLaunchSpec, MAX_REPORT_BYTES, RegistryLogin,
    UnresolvableBasePolicy,
};
use tartan_config::deployment::NamespaceBackendConfig;
use tartan_forge::Clock;
use tartan_forge::ci::{
    BackendError, CreateInstanceRequest, InstanceHandle, InstanceObservation, InstancePhase,
    RunnerBackend,
};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::auth::NamespaceAuth;
use crate::wire::{
    CommandPayload, ConnectErrorBody, ContainerSpecPayload, CreateInstancePayload,
    DOCUMENTED_PURPOSE, EgressMatcherPayload, EgressPolicyPayload, EgressRulePayload,
    InstanceIdPayload, InstanceMetadata, InstanceResponse, InstanceShape, LABEL_ATTEMPT_ID,
    LABEL_FORGE_ID, LABEL_MANAGED, LABEL_REPO_ID, LABEL_RUN_ID, ListInstancesPayload,
    ListInstancesResponse, NetworkPolicyPayload, RPC_CREATE_INSTANCE, RPC_DESCRIBE_INSTANCE,
    RPC_DESTROY_INSTANCE, RPC_LIST_INSTANCES, RPC_RUN_COMMAND_SYNC, RPC_WAIT_INSTANCE_SYNC,
    RunCommandSyncPayload, RunCommandSyncResponse, format_rfc3339_ms, parse_rfc3339_ms,
};

/// Container name inside the ephemeral Namespace VM.
const RUNNER_CONTAINER_NAME: &str = "tartan-runner";
/// Maximum Connect/JSON RPC response size read for control-plane calls (4 MiB — allows 1 MiB
/// base64-encoded report inside `BootstrapEnvelope` plus log tail and framing overhead).
const MAX_CONTROL_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum base64 length that could possibly decode to `<= MAX_REPORT_BYTES`.
const MAX_REPORT_B64_LEN: usize = MAX_REPORT_BYTES.div_ceil(3) * 4 + 16;
/// Default timeout for control-plane RPCs (`CreateInstance`, `DescribeInstance`, `ListInstances`, `DestroyInstance`).
const CONTROL_RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// Default timeout for `WaitInstanceSync` and `RunCommandSync`.
const COMMAND_RPC_TIMEOUT: Duration = Duration::from_secs(3600);
/// How long `RunCommandSync` keeps retrying while Namespace cannot yet dial the instance's
/// command agent. `WaitInstanceSync` can return before the agent is reachable.
const COMMAND_CONNECT_GRACE: Duration = Duration::from_secs(120);
/// First delay between `RunCommandSync` connect retries (capped at a tenth of the grace);
/// doubles up to [`MAX_CONNECT_BACKOFF`].
const FIRST_CONNECT_BACKOFF: Duration = Duration::from_secs(2);
const MAX_CONNECT_BACKOFF: Duration = Duration::from_secs(15);

/// Additional tuning options for [`NamespaceRunnerBackend`].
#[derive(Clone, Debug)]
pub struct NamespaceBackendOptions {
    /// VM shape requested from Namespace Compute (defaults to 4 vCPU / 8192 MiB Linux amd64).
    pub shape: InstanceShape,
    /// Path to `tartan-attempt-bootstrap` inside the runner container.
    pub bootstrap_bin: String,
    /// Optional pre-baked read-only `cue.mod/gen` directory inside the runner container.
    pub prebaked_cue_gen: Option<String>,
    /// Optional pre-baked read-only offline npm cache directory inside the runner container.
    pub npm_cache_dir: Option<String>,
    /// Timeout for control-plane RPC calls.
    pub control_timeout: Duration,
    /// Timeout for `WaitInstanceSync` / `RunCommandSync` calls.
    pub command_timeout: Duration,
    /// How long to retry `RunCommandSync` while Namespace cannot reach the instance's agent.
    pub command_connect_grace: Duration,
}

impl Default for NamespaceBackendOptions {
    fn default() -> Self {
        Self {
            shape: InstanceShape::default(),
            bootstrap_bin: "/usr/local/bin/tartan-attempt-bootstrap".to_owned(),
            prebaked_cue_gen: Some("/opt/tartan-cache/cue-gen".to_owned()),
            npm_cache_dir: Some("/opt/tartan-cache/npm".to_owned()),
            control_timeout: CONTROL_RPC_TIMEOUT,
            command_timeout: COMMAND_RPC_TIMEOUT,
            command_connect_grace: COMMAND_CONNECT_GRACE,
        }
    }
}

enum CommandExecutionState {
    Running { task: JoinHandle<()> },
    Completed(Result<RunCommandSyncResponse, BackendError>),
}

#[derive(Default)]
struct ExecutionTracker {
    /// Launch specs stored by `attempt_id` BEFORE calling `CreateInstance` so crash / ambiguous-create
    /// recovery (`find_by_attempt` -> `observe`) can still execute the bootstrapper.
    specs_by_attempt: HashMap<String, BootstrapLaunchSpec>,
    /// Mapping from `instance_id` -> `attempt_id` so completed / reaped instances prune their
    /// stored launch specs and prevent unbounded memory growth.
    attempt_by_instance: HashMap<String, String>,
    /// Per-instance `RunCommandSync` execution state.
    commands: HashMap<String, CommandExecutionState>,
}

/// Native Namespace Compute [`RunnerBackend`].
pub struct NamespaceRunnerBackend {
    forge_id: String,
    region_endpoint: String,
    egress_allowlist: Vec<String>,
    auth: Arc<NamespaceAuth>,
    control_client: reqwest::Client,
    command_client: reqwest::Client,
    clock: Arc<dyn Clock>,
    options: NamespaceBackendOptions,
    tracker: Arc<Mutex<ExecutionTracker>>,
}

impl fmt::Debug for NamespaceRunnerBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NamespaceRunnerBackend")
            .field("forge_id", &self.forge_id)
            .field("region_endpoint", &self.region_endpoint)
            .field("egress_allowlist", &self.egress_allowlist)
            .field("auth", &self.auth)
            .field("options", &self.options)
            .finish()
    }
}

impl NamespaceRunnerBackend {
    /// Constructs a [`NamespaceRunnerBackend`] from deployment config and a [`NamespaceAuth`].
    pub fn new(
        forge_id: impl Into<String>,
        config: &NamespaceBackendConfig,
        auth: Arc<NamespaceAuth>,
        clock: Arc<dyn Clock>,
        options: NamespaceBackendOptions,
    ) -> Result<Self, BackendError> {
        let control_client = reqwest::Client::builder()
            .timeout(options.control_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| {
                BackendError::Permanent(format!("build Namespace HTTP client: {err}"))
            })?;
        let command_client = reqwest::Client::builder()
            .timeout(options.command_timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| {
                BackendError::Permanent(format!("build Namespace command HTTP client: {err}"))
            })?;

        Ok(Self {
            forge_id: forge_id.into(),
            region_endpoint: config.region_endpoint.trim_end_matches('/').to_owned(),
            egress_allowlist: config.egress_allowlist.clone(),
            auth,
            control_client,
            command_client,
            clock,
            options,
            tracker: Arc::new(Mutex::new(ExecutionTracker::default())),
        })
    }

    /// Returns the forge id used to scope all `tartan.forge_id` instance labels.
    pub fn forge_id(&self) -> &str {
        &self.forge_id
    }

    fn build_launch_spec(&self, req: &CreateInstanceRequest) -> BootstrapLaunchSpec {
        let ref_name = if req.ref_name.trim().is_empty() {
            "refs/heads/main".to_owned()
        } else {
            req.ref_name.clone()
        };
        let event = if req.event.trim().is_empty() {
            "push".to_owned()
        } else {
            req.event.clone()
        };
        BootstrapLaunchSpec {
            clone_url: req.clone_url.clone(),
            head_sha: req.head_sha.clone(),
            base_sha: req.base_sha.clone(),
            no_base_reason: req.no_base_reason.clone(),
            base_mode: BaseCompareMode::Revision,
            on_unresolvable: UnresolvableBasePolicy::Fail,
            project_root: req.project_root.clone(),
            pipeline_name: req.pipeline_name.clone(),
            run_id: req.run_id.clone(),
            attempt_id: req.attempt_id.clone(),
            ref_name,
            event,
            registry: tartan_forge::ci::registry::quarantine_prefix(
                &req.clone_url,
                &req.attempt_id,
            )
            .map(|(host, image_prefix)| RegistryLogin {
                host,
                image_prefix,
                grant: tartan_forge::ci::registry::registry_grant(
                    &req.attempt_id,
                    &req.lease_token,
                ),
            }),
        }
    }

    fn build_bootstrap_args(
        &self,
        spec: &BootstrapLaunchSpec,
    ) -> Result<Vec<String>, BackendError> {
        let json = serde_json::to_vec(spec)
            .map_err(|err| BackendError::Permanent(format!("serialize bootstrap spec: {err}")))?;
        let mut args = vec!["--spec-b64".to_owned(), STANDARD.encode(json)];
        if let Some(cue_gen) = &self.options.prebaked_cue_gen {
            args.push("--prebaked-cue-gen".to_owned());
            args.push(cue_gen.clone());
        }
        if let Some(npm_cache) = &self.options.npm_cache_dir {
            args.push("--npm-cache-dir".to_owned());
            args.push(npm_cache.clone());
        }
        Ok(args)
    }

    fn build_network_policy(&self) -> NetworkPolicyPayload {
        NetworkPolicyPayload {
            egress: EgressPolicyPayload {
                mode: "BLOCK".to_owned(),
                rules: self
                    .egress_allowlist
                    .iter()
                    .map(|target| EgressRulePayload {
                        op: "ALLOW".to_owned(),
                        // Namespace matches exact domain names; the allowlist may carry a port.
                        matcher: EgressMatcherPayload {
                            match_domains: vec![
                                target
                                    .rsplit_once(':')
                                    .filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit()))
                                    .map_or(target.as_str(), |(host, _)| host)
                                    .to_owned(),
                            ],
                        },
                    })
                    .collect(),
            },
        }
    }

    fn metadata_to_handle(&self, meta: &InstanceMetadata) -> InstanceHandle {
        let created_at_ms = meta
            .created_at
            .as_deref()
            .and_then(parse_rfc3339_ms)
            .unwrap_or_else(|| self.clock.now_ms());
        let deadline_at_ms = meta.deadline.as_deref().and_then(parse_rfc3339_ms);
        InstanceHandle {
            instance_id: meta.instance_id.clone(),
            attempt_id: meta
                .labels
                .get(LABEL_ATTEMPT_ID)
                .cloned()
                .unwrap_or_default(),
            run_id: meta.labels.get(LABEL_RUN_ID).cloned().unwrap_or_default(),
            repo_id: meta.labels.get(LABEL_REPO_ID).cloned().unwrap_or_default(),
            created_at_ms,
            deadline_at_ms,
        }
    }

    async fn call_rpc<Req, Resp>(
        client: &reqwest::Client,
        region_endpoint: &str,
        auth: &NamespaceAuth,
        rpc_path: &str,
        body: &Req,
    ) -> Result<Resp, BackendError>
    where
        Req: Serialize + Sync,
        Resp: DeserializeOwned,
    {
        let url = format!("{region_endpoint}{rpc_path}");
        let mut retried = false;

        loop {
            let token = auth.bearer_token().await?;
            let response = client
                .post(&url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "application/json")
                .bearer_auth(&token)
                .json(body)
                .send()
                .await
                .map_err(|err| {
                    BackendError::Transient(format!(
                        "Namespace RPC {rpc_path} transport error: {err}"
                    ))
                })?;

            let status = response.status();
            let bytes = response.bytes().await.map_err(|err| {
                BackendError::Transient(format!("Namespace RPC {rpc_path} body read error: {err}"))
            })?;

            if bytes.len() > MAX_CONTROL_RESPONSE_BYTES {
                return Err(BackendError::Permanent(format!(
                    "Namespace RPC {rpc_path} response exceeded {MAX_CONTROL_RESPONSE_BYTES} bytes"
                )));
            }

            if status.is_success() {
                return serde_json::from_slice::<Resp>(&bytes).map_err(|err| {
                    BackendError::Permanent(format!("decode Namespace RPC {rpc_path} JSON: {err}"))
                });
            }

            let parsed_err = serde_json::from_slice::<ConnectErrorBody>(&bytes).ok();
            let connect_code = parsed_err
                .as_ref()
                .and_then(|e| e.code.as_deref())
                .unwrap_or_default();

            let is_unauthenticated =
                status.as_u16() == 401 || connect_code.eq_ignore_ascii_case("unauthenticated");
            if is_unauthenticated && auth.supports_refresh() && !retried {
                auth.invalidate_if_matches(&token).await;
                retried = true;
                continue;
            }

            return Err(classify_rpc_error(
                rpc_path,
                status.as_u16(),
                parsed_err,
                &bytes,
            ));
        }
    }

    fn spawn_command_runner(
        &self,
        instance_id: String,
        bootstrap_args: Vec<String>,
        command_endpoint: Option<String>,
    ) -> JoinHandle<()> {
        let client = self.command_client.clone();
        let region_endpoint = self.region_endpoint.clone();
        let command_endpoint = command_endpoint.unwrap_or_else(|| region_endpoint.clone());
        let auth = self.auth.clone();
        let tracker = self.tracker.clone();
        let bootstrap_bin = self.options.bootstrap_bin.clone();
        let connect_grace = self.options.command_connect_grace;

        tokio::spawn(async move {
            // Wait until the VM is ready before invoking CommandService/RunCommandSync.
            let wait_payload = InstanceIdPayload {
                instance_id: instance_id.clone(),
            };
            let result = match Self::call_rpc::<_, serde_json::Value>(
                &client,
                &region_endpoint,
                &auth,
                RPC_WAIT_INSTANCE_SYNC,
                &wait_payload,
            )
            .await
            {
                Ok(_) => {
                    let mut command = Vec::with_capacity(1 + bootstrap_args.len());
                    command.push(bootstrap_bin);
                    command.extend(bootstrap_args);
                    let run_payload = RunCommandSyncPayload {
                        instance_id: instance_id.clone(),
                        target_container_name: RUNNER_CONTAINER_NAME.to_owned(),
                        command: CommandPayload { command },
                    };
                    let give_up_at = tokio::time::Instant::now() + connect_grace;
                    let mut backoff = FIRST_CONNECT_BACKOFF.min(connect_grace / 10);
                    loop {
                        let result = Self::call_rpc::<_, RunCommandSyncResponse>(
                            &client,
                            &command_endpoint,
                            &auth,
                            RPC_RUN_COMMAND_SYNC,
                            &run_payload,
                        )
                        .await;
                        match result {
                            Err(BackendError::Transient(ref msg))
                                if agent_not_reachable(msg)
                                    && tokio::time::Instant::now() + backoff < give_up_at =>
                            {
                                tokio::time::sleep(backoff).await;
                                backoff = (backoff * 2).min(MAX_CONNECT_BACKOFF);
                            }
                            other => break other,
                        }
                    }
                }
                Err(err) => Err(err),
            };

            let mut guard = tracker.lock().await;
            guard
                .commands
                .insert(instance_id, CommandExecutionState::Completed(result));
        })
    }

    async fn abort_and_forget(&self, instance_id: &str) {
        let mut guard = self.tracker.lock().await;
        if let Some(CommandExecutionState::Running { task }) = guard.commands.remove(instance_id) {
            task.abort();
        }
        if let Some(attempt_id) = guard.attempt_by_instance.remove(instance_id) {
            guard.specs_by_attempt.remove(&attempt_id);
        }
    }
}

#[async_trait]
impl RunnerBackend for NamespaceRunnerBackend {
    fn name(&self) -> &'static str {
        "namespace"
    }

    async fn create(&self, req: &CreateInstanceRequest) -> Result<InstanceHandle, BackendError> {
        if !is_digest_pinned(&req.runner_image) {
            return Err(BackendError::Permanent(format!(
                "runner_image {:?} must be digest-pinned (@sha256:<64 hex>)",
                req.runner_image
            )));
        }

        let spec = self.build_launch_spec(req);

        // Persist launch spec by attempt_id before calling CreateInstance so ambiguous-create
        // recovery (`find_by_attempt` -> `observe`) has the launch spec ready.
        {
            let mut guard = self.tracker.lock().await;
            guard.specs_by_attempt.insert(req.attempt_id.clone(), spec);
        }

        let now_ms = self.clock.now_ms();
        let deadline_ms = now_ms.saturating_add(
            i64::try_from(req.deadline_secs)
                .unwrap_or(900)
                .saturating_mul(1000),
        );
        let deadline_rfc3339 = format_rfc3339_ms(deadline_ms);

        let mut labels = BTreeMap::new();
        labels.insert(LABEL_MANAGED.to_owned(), "true".to_owned());
        labels.insert(LABEL_FORGE_ID.to_owned(), self.forge_id.clone());
        labels.insert(LABEL_REPO_ID.to_owned(), req.repo_id.clone());
        labels.insert(LABEL_RUN_ID.to_owned(), req.run_id.clone());
        labels.insert(LABEL_ATTEMPT_ID.to_owned(), req.attempt_id.clone());

        // Keep container PID 1 in idle standby mode so it never races with `CommandService/RunCommandSync`,
        // which executes `tartan-attempt-bootstrap --spec-b64 ...` strictly once and captures the
        // structured `BootstrapEnvelope` stdout.
        let standby_secs = req.deadline_secs.saturating_add(60);
        let payload = CreateInstancePayload {
            shape: self.options.shape.clone(),
            documented_purpose: DOCUMENTED_PURPOSE.to_owned(),
            deadline: deadline_rfc3339,
            labels,
            network_policy: self.build_network_policy(),
            containers: vec![ContainerSpecPayload {
                name: RUNNER_CONTAINER_NAME.to_owned(),
                image_ref: req.runner_image.clone(),
                command: vec![self.options.bootstrap_bin.clone()],
                args: vec![
                    "--standby".to_owned(),
                    "--standby-max-secs".to_owned(),
                    standby_secs.to_string(),
                ],
                // Explicitly no writable shared cache volumes and no secret/token env vars.
                volumes: Vec::new(),
                env: BTreeMap::new(),
            }],
        };

        let response: InstanceResponse = Self::call_rpc(
            &self.control_client,
            &self.region_endpoint,
            &self.auth,
            RPC_CREATE_INSTANCE,
            &payload,
        )
        .await?;
        let meta = response.into_metadata();
        if meta.instance_id.trim().is_empty() {
            return Err(BackendError::Permanent(
                "Namespace CreateInstance returned empty instance_id".to_owned(),
            ));
        }

        {
            let mut guard = self.tracker.lock().await;
            guard
                .attempt_by_instance
                .insert(meta.instance_id.clone(), req.attempt_id.clone());
        }

        let created_at_ms = meta
            .created_at
            .as_deref()
            .and_then(parse_rfc3339_ms)
            .unwrap_or(now_ms);
        let effective_deadline = meta
            .deadline
            .as_deref()
            .and_then(parse_rfc3339_ms)
            .or(Some(deadline_ms));

        Ok(InstanceHandle {
            instance_id: meta.instance_id,
            attempt_id: req.attempt_id.clone(),
            run_id: req.run_id.clone(),
            repo_id: req.repo_id.clone(),
            created_at_ms,
            deadline_at_ms: effective_deadline,
        })
    }

    async fn find_by_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<InstanceHandle>, BackendError> {
        let filter = ListInstancesPayload::equal(&[
            (LABEL_MANAGED, "true"),
            (LABEL_FORGE_ID, &self.forge_id),
            (LABEL_ATTEMPT_ID, attempt_id),
        ]);

        let resp: ListInstancesResponse = Self::call_rpc(
            &self.control_client,
            &self.region_endpoint,
            &self.auth,
            RPC_LIST_INSTANCES,
            &filter,
        )
        .await?;

        let found = resp
            .instances
            .into_iter()
            .find(|inst| {
                inst.labels.get(LABEL_ATTEMPT_ID).map(String::as_str) == Some(attempt_id)
                    && inst.labels.get(LABEL_FORGE_ID).map(String::as_str)
                        == Some(self.forge_id.as_str())
                    && !is_destroyed_status(inst.status.as_deref())
            })
            .map(|inst| self.metadata_to_handle(&inst));

        Ok(found)
    }

    async fn observe(&self, instance_id: &str) -> Result<InstanceObservation, BackendError> {
        // 1. Check if an in-flight `RunCommandSync` task has already completed.
        let finished_cmd = {
            let mut guard = self.tracker.lock().await;
            match guard.commands.get(instance_id) {
                Some(CommandExecutionState::Completed(_)) => {
                    match guard.commands.remove(instance_id) {
                        Some(CommandExecutionState::Completed(res)) => Some(res),
                        _ => None,
                    }
                }
                _ => None,
            }
        };

        if let Some(cmd_result) = finished_cmd {
            self.abort_and_forget(instance_id).await;
            let phase = match cmd_result {
                Ok(resp) => decode_command_response(&resp),
                Err(BackendError::NotFound(reason)) => InstancePhase::Lost { reason },
                Err(err) => InstancePhase::Exited {
                    exit_code: 1,
                    report_bytes: None,
                    timed_out: false,
                    cancelled: false,
                    infra_error: Some(err.to_string()),
                },
            };
            return Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase,
            });
        }

        // 2. Query Namespace `ComputeService/DescribeInstance`.
        let response: InstanceResponse = Self::call_rpc(
            &self.control_client,
            &self.region_endpoint,
            &self.auth,
            RPC_DESCRIBE_INSTANCE,
            &InstanceIdPayload {
                instance_id: instance_id.to_owned(),
            },
        )
        .await?;
        let command_endpoint = response.command_service_endpoint();
        let meta = response.into_metadata();

        // If Namespace directly surfaced a bootstrap envelope on the instance metadata, use it.
        if let Some(envelope) = &meta.bootstrap_envelope {
            return Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: envelope_to_phase(envelope),
            });
        }
        if let Some(stdout) = meta.stdout.as_deref()
            && let Some(envelope) = parse_bootstrap_envelope(stdout)
        {
            return Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: envelope_to_phase(&envelope),
            });
        }

        let status_upper = meta
            .status
            .as_deref()
            .unwrap_or("RUNNING")
            .to_ascii_uppercase();

        match status_upper.as_str() {
            "CREATING" | "STARTING" | "PENDING" | "PROVISIONING" => Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: InstancePhase::Pending,
            }),
            "EXPIRED" | "TIMED_OUT" | "DEADLINE_EXCEEDED" => {
                self.abort_and_forget(instance_id).await;
                Ok(InstanceObservation {
                    instance_id: instance_id.to_owned(),
                    phase: InstancePhase::Exited {
                        exit_code: 124,
                        report_bytes: None,
                        timed_out: true,
                        cancelled: false,
                        infra_error: None,
                    },
                })
            }
            "CANCELLED" | "CANCELED" => {
                self.abort_and_forget(instance_id).await;
                Ok(InstanceObservation {
                    instance_id: instance_id.to_owned(),
                    phase: InstancePhase::Exited {
                        exit_code: 137,
                        report_bytes: None,
                        timed_out: false,
                        cancelled: true,
                        infra_error: None,
                    },
                })
            }
            "DESTROYED" | "DELETED" | "GONE" | "LOST" => {
                self.abort_and_forget(instance_id).await;
                Ok(InstanceObservation {
                    instance_id: instance_id.to_owned(),
                    phase: InstancePhase::Lost {
                        reason: meta
                            .termination_reason
                            .unwrap_or_else(|| format!("instance entered status {status_upper}")),
                    },
                })
            }
            "FAILED" | "ERROR" => {
                self.abort_and_forget(instance_id).await;
                Ok(InstanceObservation {
                    instance_id: instance_id.to_owned(),
                    phase: InstancePhase::Exited {
                        exit_code: meta.exit_code.unwrap_or(1),
                        report_bytes: None,
                        timed_out: false,
                        cancelled: false,
                        infra_error: Some(
                            meta.termination_reason
                                .unwrap_or_else(|| "Namespace compute instance failed".to_owned()),
                        ),
                    },
                })
            }
            "COMPLETED" | "EXITED" | "STOPPED" => {
                self.abort_and_forget(instance_id).await;
                Ok(InstanceObservation {
                    instance_id: instance_id.to_owned(),
                    phase: InstancePhase::Exited {
                        exit_code: meta.exit_code.unwrap_or(0),
                        report_bytes: None,
                        timed_out: false,
                        cancelled: false,
                        infra_error: meta.termination_reason,
                    },
                })
            }
            // "RUNNING" | "READY" | other active states: kick off `RunCommandSync` once if we
            // have the launch spec and haven't already started it.
            _ => {
                let maybe_spec = {
                    let guard = self.tracker.lock().await;
                    if guard.commands.contains_key(instance_id) {
                        None
                    } else {
                        meta.labels.get(LABEL_ATTEMPT_ID).and_then(|att_id| {
                            guard
                                .specs_by_attempt
                                .get(att_id)
                                .cloned()
                                .map(|spec| (att_id.clone(), spec))
                        })
                    }
                };
                if let Some((att_id, spec)) = maybe_spec {
                    let args = self.build_bootstrap_args(&spec)?;
                    let mut guard = self.tracker.lock().await;
                    if !guard.commands.contains_key(instance_id) {
                        guard
                            .attempt_by_instance
                            .insert(instance_id.to_owned(), att_id);
                        let task = self.spawn_command_runner(
                            instance_id.to_owned(),
                            args,
                            command_endpoint.clone(),
                        );
                        guard.commands.insert(
                            instance_id.to_owned(),
                            CommandExecutionState::Running { task },
                        );
                    }
                }
                Ok(InstanceObservation {
                    instance_id: instance_id.to_owned(),
                    phase: InstancePhase::Running,
                })
            }
        }
    }

    async fn cancel(&self, instance_id: &str) -> Result<(), BackendError> {
        self.reap(instance_id).await
    }

    async fn reap(&self, instance_id: &str) -> Result<(), BackendError> {
        self.abort_and_forget(instance_id).await;
        match Self::call_rpc::<_, serde_json::Value>(
            &self.control_client,
            &self.region_endpoint,
            &self.auth,
            RPC_DESTROY_INSTANCE,
            &InstanceIdPayload {
                instance_id: instance_id.to_owned(),
            },
        )
        .await
        {
            Ok(_) | Err(BackendError::NotFound(_)) => Ok(()),
            Err(err) => Err(err),
        }
    }

    async fn list_managed(&self) -> Result<Vec<InstanceHandle>, BackendError> {
        let filter = ListInstancesPayload::equal(&[
            (LABEL_MANAGED, "true"),
            (LABEL_FORGE_ID, &self.forge_id),
        ]);

        let resp: ListInstancesResponse = Self::call_rpc(
            &self.control_client,
            &self.region_endpoint,
            &self.auth,
            RPC_LIST_INSTANCES,
            &filter,
        )
        .await?;

        Ok(resp
            .instances
            .into_iter()
            .filter(|inst| {
                inst.labels.get(LABEL_MANAGED).map(String::as_str) == Some("true")
                    && inst.labels.get(LABEL_FORGE_ID).map(String::as_str)
                        == Some(self.forge_id.as_str())
                    && !is_destroyed_status(inst.status.as_deref())
            })
            .map(|inst| self.metadata_to_handle(&inst))
            .collect())
    }
}

fn decode_command_response(resp: &RunCommandSyncResponse) -> InstancePhase {
    if let Some(envelope) = parse_bootstrap_envelope(&resp.stdout) {
        return envelope_to_phase(&envelope);
    }
    if resp.exit_code != 0 {
        return InstancePhase::Exited {
            exit_code: resp.exit_code,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: None,
        };
    }
    // Exit 0 without a valid BootstrapEnvelope -> report_bytes: None causes CiLedger to mark report_invalid.
    InstancePhase::Exited {
        exit_code: 0,
        report_bytes: None,
        timed_out: false,
        cancelled: false,
        infra_error: None,
    }
}

fn parse_bootstrap_envelope(stdout: &str) -> Option<BootstrapEnvelope> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(env) = serde_json::from_str::<BootstrapEnvelope>(trimmed) {
        return Some(env);
    }
    // Fallback: search backwards for the final JSON line printed by tartan-attempt-bootstrap.
    for line in trimmed.lines().rev() {
        let line = line.trim();
        if line.starts_with('{')
            && line.ends_with('}')
            && let Ok(env) = serde_json::from_str::<BootstrapEnvelope>(line)
        {
            return Some(env);
        }
    }
    None
}

fn envelope_to_phase(envelope: &BootstrapEnvelope) -> InstancePhase {
    // Reject exit 0 if head_sha was not verified by bootstrap.
    if envelope.exit_code == 0 && !envelope.head_sha_verified {
        return InstancePhase::Exited {
            exit_code: 0,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: None,
        };
    }

    if envelope.report_oversized {
        // Trigger CiLedger's exact oversized-report `report_invalid` rejection without storing in S3.
        return InstancePhase::Exited {
            exit_code: envelope.exit_code,
            report_bytes: Some(vec![b' '; MAX_REPORT_BYTES + 1]),
            timed_out: false,
            cancelled: false,
            infra_error: None,
        };
    }

    let report_bytes = match envelope.report_bytes_b64.as_deref() {
        Some(b64) => {
            if b64.len() > MAX_REPORT_B64_LEN {
                Some(vec![b' '; MAX_REPORT_BYTES + 1])
            } else {
                match STANDARD.decode(b64.trim()) {
                    Ok(bytes) if bytes.len() <= MAX_REPORT_BYTES => Some(bytes),
                    Ok(_) => Some(vec![b' '; MAX_REPORT_BYTES + 1]),
                    Err(_) => Some(b"{invalid-base64-report".to_vec()),
                }
            }
        }
        None => None,
    };

    InstancePhase::Exited {
        exit_code: envelope.exit_code,
        report_bytes,
        timed_out: false,
        cancelled: false,
        infra_error: None,
    }
}

fn is_destroyed_status(status: Option<&str>) -> bool {
    status.is_some_and(|s| {
        matches!(
            s.to_ascii_uppercase().as_str(),
            "DESTROYED" | "DELETED" | "GONE"
        )
    })
}

fn is_digest_pinned(image: &str) -> bool {
    let Some((name, digest)) = image.rsplit_once("@sha256:") else {
        return false;
    };
    !name.is_empty()
        && digest.len() == 64
        && digest
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

/// True when Namespace's command service could not open a connection to the instance's agent,
/// so the command was never delivered and retrying cannot run it twice.
fn agent_not_reachable(msg: &str) -> bool {
    msg.contains("RunCommandSync")
        && (msg.contains("Error while dialing") || msg.contains("connection refused"))
}

fn classify_rpc_error(
    rpc_path: &str,
    status: u16,
    parsed: Option<ConnectErrorBody>,
    raw: &[u8],
) -> BackendError {
    let code = parsed
        .as_ref()
        .and_then(|e| e.code.as_deref())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let msg = parsed
        .as_ref()
        .and_then(|e| e.message.as_deref())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            let text = String::from_utf8_lossy(raw);
            let trimmed = text.trim();
            if trimmed.len() > 256 {
                let end = trimmed.floor_char_boundary(256);
                format!("{}...", &trimmed[..end])
            } else {
                trimmed.to_owned()
            }
        });
    let summary = format!("Namespace {rpc_path} HTTP {status} ({code}): {msg}");

    if status == 404 || code == "not_found" {
        return BackendError::NotFound(summary);
    }
    if status == 429 || code == "resource_exhausted" {
        return BackendError::QuotaExceeded(summary);
    }
    if matches!(status, 408 | 500..=599)
        || matches!(
            code.as_str(),
            "unavailable" | "deadline_exceeded" | "aborted" | "internal"
        )
    {
        return BackendError::Transient(summary);
    }
    BackendError::Permanent(summary)
}
