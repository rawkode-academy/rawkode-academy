//! [`NamespaceRunnerBackend`] implementing [`tartan_forge::ci::RunnerBackend`] against
//! Namespace Compute (`ComputeService` and `CommandService`) over HTTPS Connect/JSON.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tartan_attempt_bootstrap::{
    BaseCompareMode, BootstrapEnvelope, BootstrapLaunchSpec, IDENTITY_SECRET_ENV_VAR,
    INPUTS_ENV_VAR, MAX_REPORT_BYTES, REGISTRY_GRANT_ENV_VAR, RESULT_TOKEN_ENV_VAR, RegistryLogin,
    UnresolvableBasePolicy,
};
use tartan_config::deployment::{MAX_CI_DEADLINE_SECS, NamespaceBackendConfig, RunnerPlacement};
use tartan_forge::Clock;
use tartan_forge::ci::{
    BackendError, CreateInstanceRequest, ExitDiagnostics, InstanceHandle, InstanceObservation,
    InstancePhase, RunnerAvailability, RunnerBackend,
};
use tokio::sync::Mutex;
use tokio::task::JoinHandle;

use crate::auth::{
    HTTP_CONNECT_TIMEOUT, HTTP2_KEEPALIVE_INTERVAL, HTTP2_KEEPALIVE_TIMEOUT, NamespaceAuth,
    read_response_bounded, validate_endpoint_https,
};
use crate::wire::{
    CommandPayload, ConnectErrorBody, ContainerSpecPayload, CreateInstancePayload,
    DOCUMENTED_PURPOSE, EgressMatcherPayload, EgressPolicyPayload, EgressRulePayload,
    EnvVarPayload, InstanceIdPayload, InstanceMetadata, InstanceResponse, InstanceShape,
    LABEL_ATTEMPT_ID, LABEL_FORGE_ID, LABEL_MANAGED, LABEL_POOL, LABEL_REPO_ID, LABEL_RUN_ID,
    ListInstancesPayload, ListInstancesResponse, NetworkPolicyPayload, RPC_CREATE_INSTANCE,
    RPC_DESCRIBE_INSTANCE, RPC_DESTROY_INSTANCE, RPC_LIST_INSTANCES, RPC_RUN_COMMAND_SYNC,
    RPC_WAIT_INSTANCE_SYNC, RunCommandSyncPayload, RunCommandSyncResponse, format_rfc3339_ms,
    parse_rfc3339_ms,
};

/// Container name inside the ephemeral Namespace VM.
const RUNNER_CONTAINER_NAME: &str = "tartan-runner";

/// Prepares a VM from the runner image and starts the attempt on it, for
/// `ci.backend.namespace.runner: "vm"`. Runs as `sh -c <script> tartan-vm-start <image>
/// <standby secs> <bootstrap args...>`.
const VM_START_SCRIPT: &str = include_str!("vm_start.sh");
/// Maximum Connect/JSON RPC response size read for control-plane calls (4 MiB — allows 1 MiB
/// base64-encoded report inside `BootstrapEnvelope` plus log tail and framing overhead).
const MAX_CONTROL_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum base64 length that could possibly decode to `<= MAX_REPORT_BYTES`.
const MAX_REPORT_B64_LEN: usize = MAX_REPORT_BYTES.div_ceil(3) * 4 + 16;
/// Default timeout for control-plane RPCs (`CreateInstance`, `DescribeInstance`, `ListInstances`, `DestroyInstance`).
const CONTROL_RPC_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the forge waits to read a runner's log from an attempt that never reported.
const RUNNER_LOG_TIMEOUT: Duration = Duration::from_secs(60);

/// Default timeout for `WaitInstanceSync` and `RunCommandSync`.
const COMMAND_RPC_TIMEOUT: Duration = Duration::from_secs(3600);
/// How long after its first failure `RunCommandSync` is retried: `WaitInstanceSync` can return
/// before the instance's command agent is reachable, and Namespace sometimes drops the
/// connection while the start is under way.
const COMMAND_CONNECT_GRACE: Duration = Duration::from_secs(120);
/// First delay between `RunCommandSync` retries (capped at a tenth of the grace);
/// doubles up to [`MAX_CONNECT_BACKOFF`].
const FIRST_CONNECT_BACKOFF: Duration = Duration::from_secs(2);
/// Lower bound on connect retry backoff so tiny `command_connect_grace` values never spin at
/// `Duration::ZERO`.
const MIN_CONNECT_BACKOFF: Duration = Duration::from_millis(50);
const MAX_CONNECT_BACKOFF: Duration = Duration::from_secs(15);
/// Maximum pages fetched in a single `ListInstances` pagination loop (guards against cursor cycles).
const MAX_LIST_PAGES: usize = 100;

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
    /// How long after its first failure to retry `RunCommandSync` when Namespace cannot reach
    /// the instance's agent or drops the connection.
    pub command_connect_grace: Duration,
    /// Base URL runners push their result to (`<base>/-/ci/attempts/<id>/result`). `None`
    /// derives it from the attempt's `https://` clone URL, which is the forge's own address.
    pub result_base_url: Option<String>,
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
            result_base_url: None,
        }
    }
}

enum CommandExecutionState {
    /// The short `RunCommandSync` that starts the detached bootstrap is in flight.
    Running { task: JoinHandle<()> },
    /// The bootstrap is running detached; its result arrives through the forge
    /// (`CreateInstanceRequest::runner_result`).
    Started,
    /// Starting the bootstrap failed.
    Completed(Result<RunCommandSyncResponse, BackendError>),
}

/// Everything needed to start one attempt's bootstrap.
#[derive(Clone)]
struct LaunchPlan {
    spec: BootstrapLaunchSpec,
    /// Where the bootstrap pushes its result.
    result_url: String,
    /// The secret it presents there ([`tartan_forge::ci::registry::result_secret`]).
    result_secret: String,
    /// The secret the job presents for a signed identity token
    /// ([`tartan_forge::ci::registry::identity_secret`]).
    identity_secret: String,
    /// The variables of the run's inputs.
    inputs: BTreeMap<String, String>,
    /// The runner image the attempt runs from (in a container) or is prepared from (on a VM).
    runner_image: String,
}

#[derive(Default)]
struct ExecutionTracker {
    /// Launch specs stored by `attempt_id` BEFORE calling `CreateInstance` so crash / ambiguous-create
    /// recovery (`find_by_attempt` -> `observe`) can still execute the bootstrapper.
    specs_by_attempt: HashMap<String, LaunchPlan>,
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
    /// Where attempts run on their instance.
    runner: RunnerPlacement,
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
        let https_only = validate_endpoint_https(&config.region_endpoint, "Namespace compute")?;
        let mut validated_egress = Vec::with_capacity(config.egress_allowlist.len());
        for target in &config.egress_allowlist {
            validated_egress.push(validate_egress_target(target)?);
        }

        let control_client = reqwest::Client::builder()
            .connect_timeout(HTTP_CONNECT_TIMEOUT)
            .timeout(options.control_timeout)
            .http2_keep_alive_interval(Some(HTTP2_KEEPALIVE_INTERVAL))
            .http2_keep_alive_timeout(HTTP2_KEEPALIVE_TIMEOUT)
            .http2_keep_alive_while_idle(true)
            .tcp_keepalive(Some(HTTP2_KEEPALIVE_INTERVAL))
            .https_only(https_only)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| {
                BackendError::Permanent(format!("build Namespace HTTP client: {err}"))
            })?;
        let command_client = reqwest::Client::builder()
            .connect_timeout(HTTP_CONNECT_TIMEOUT)
            .timeout(options.command_timeout)
            .http2_keep_alive_interval(Some(HTTP2_KEEPALIVE_INTERVAL))
            .http2_keep_alive_timeout(HTTP2_KEEPALIVE_TIMEOUT)
            .http2_keep_alive_while_idle(true)
            .tcp_keepalive(Some(HTTP2_KEEPALIVE_INTERVAL))
            .https_only(https_only)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|err| {
                BackendError::Permanent(format!("build Namespace command HTTP client: {err}"))
            })?;

        Ok(Self {
            forge_id: forge_id.into(),
            region_endpoint: config.region_endpoint.trim_end_matches('/').to_owned(),
            egress_allowlist: validated_egress,
            auth,
            control_client,
            command_client,
            clock,
            options,
            runner: config.runner,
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
        let (traceparent, tracestate) = tartan_telemetry::current_trace_headers();
        BootstrapLaunchSpec {
            clone_url: req.clone_url.clone(),
            head_sha: req.head_sha.clone(),
            base_sha: req.base_sha.clone(),
            no_base_reason: req.no_base_reason.clone(),
            base_mode: BaseCompareMode::Revision,
            on_unresolvable: UnresolvableBasePolicy::Fail,
            // A project at the top of its repository has an empty root, and the runner takes a path.
            project_root: if req.project_root.is_empty() {
                ".".to_owned()
            } else {
                req.project_root.clone()
            },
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
            deadline_secs: Some(req.deadline_secs),
            traceparent,
            tracestate,
        }
    }

    fn build_launch_plan(&self, req: &CreateInstanceRequest) -> Result<LaunchPlan, BackendError> {
        let base = match &self.options.result_base_url {
            Some(base) => base.trim_end_matches('/').to_owned(),
            None => req
                .clone_url
                .strip_prefix("https://")
                .and_then(|rest| rest.split('/').next())
                .filter(|host| !host.is_empty() && !host.contains('@'))
                .map(|host| format!("https://{host}"))
                .ok_or_else(|| {
                    BackendError::Permanent(format!(
                        "cannot tell where the runner should push its result: clone URL {:?} is not https",
                        req.clone_url
                    ))
                })?,
        };
        Ok(LaunchPlan {
            spec: self.build_launch_spec(req),
            result_url: format!("{base}/-/ci/attempts/{}/result", req.attempt_id),
            result_secret: tartan_forge::ci::registry::result_secret(
                &req.attempt_id,
                &req.lease_token,
            ),
            identity_secret: tartan_forge::ci::registry::identity_secret(
                &req.attempt_id,
                &req.lease_token,
            ),
            inputs: tartan_config::inputs::variables(&req.inputs),
            runner_image: req.runner_image.clone(),
        })
    }

    /// Builds bootstrap CLI arguments and per-command environment variables.
    ///
    /// Keeps [`RegistryLogin::grant`] strictly out of `--spec-b64` CLI argv so the secret never
    /// appears in `/proc/<pid>/cmdline`; `tartan-attempt-bootstrap` hydrates it from
    /// [`REGISTRY_GRANT_ENV_VAR`].
    fn build_bootstrap_invocation(
        &self,
        plan: &LaunchPlan,
    ) -> Result<(Vec<String>, BTreeMap<String, String>), BackendError> {
        let mut cli_spec = plan.spec.clone();
        let mut env = BTreeMap::new();
        env.insert(RESULT_TOKEN_ENV_VAR.to_owned(), plan.result_secret.clone());
        env.insert(
            IDENTITY_SECRET_ENV_VAR.to_owned(),
            plan.identity_secret.clone(),
        );
        if !plan.inputs.is_empty() {
            let inputs = serde_json::to_string(&plan.inputs)
                .map_err(|err| BackendError::Permanent(format!("serialize inputs: {err}")))?;
            env.insert(INPUTS_ENV_VAR.to_owned(), inputs);
        }
        if let Some(registry) = cli_spec.registry.as_mut()
            && !registry.grant.is_empty()
        {
            let grant = std::mem::take(&mut registry.grant);
            env.insert(REGISTRY_GRANT_ENV_VAR.to_owned(), grant);
        }
        let json = serde_json::to_vec(&cli_spec)
            .map_err(|err| BackendError::Permanent(format!("serialize bootstrap spec: {err}")))?;
        // `--detach` returns as soon as the attempt has started: Namespace cuts a
        // `RunCommandSync` held open for minutes, so the build never runs inside one and pushes
        // its result to the forge instead.
        let mut args = vec![
            "--detach".to_owned(),
            "--result-url".to_owned(),
            plan.result_url.clone(),
            "--spec-b64".to_owned(),
            STANDARD.encode(json),
        ];
        if let Some(cue_gen) = &self.options.prebaked_cue_gen {
            args.push("--prebaked-cue-gen".to_owned());
            args.push(cue_gen.clone());
        }
        if let Some(npm_cache) = &self.options.npm_cache_dir {
            args.push("--npm-cache-dir".to_owned());
            args.push(npm_cache.clone());
        }
        Ok((args, env))
    }

    /// The command that starts the attempt, and the container it runs in (empty: the VM).
    fn start_command(
        &self,
        plan: &LaunchPlan,
        bootstrap_args: Vec<String>,
    ) -> (Vec<String>, String) {
        match self.runner {
            RunnerPlacement::Container => {
                let mut command = Vec::with_capacity(1 + bootstrap_args.len());
                command.push(self.options.bootstrap_bin.clone());
                command.extend(bootstrap_args);
                (command, RUNNER_CONTAINER_NAME.to_owned())
            }
            RunnerPlacement::Vm => {
                let standby_secs = plan
                    .spec
                    .deadline_secs
                    .unwrap_or(MAX_CI_DEADLINE_SECS)
                    .saturating_add(60);
                let mut command = vec![
                    "/bin/sh".to_owned(),
                    "-c".to_owned(),
                    VM_START_SCRIPT.to_owned(),
                    "tartan-vm-start".to_owned(),
                    plan.runner_image.clone(),
                    standby_secs.to_string(),
                ];
                command.extend(bootstrap_args);
                (command, String::new())
            }
        }
    }

    /// The container the runner's own commands run in (empty: the VM).
    fn runner_container(&self) -> String {
        match self.runner {
            RunnerPlacement::Container => RUNNER_CONTAINER_NAME.to_owned(),
            RunnerPlacement::Vm => String::new(),
        }
    }

    fn build_network_policy(&self, extra: &BTreeSet<String>) -> NetworkPolicyPayload {
        NetworkPolicyPayload {
            egress: EgressPolicyPayload {
                mode: "BLOCK".to_owned(),
                rules: self
                    .egress_allowlist
                    .iter()
                    .chain(
                        extra
                            .iter()
                            .filter(|host| !self.egress_allowlist.contains(host)),
                    )
                    .map(|domain| EgressRulePayload {
                        op: "ALLOW".to_owned(),
                        matcher: EgressMatcherPayload {
                            match_domains: vec![domain.clone()],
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
        let pool = meta
            .labels
            .get(LABEL_POOL)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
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
            pool,
        }
    }

    #[tracing::instrument(skip(client, region_endpoint, auth, body), fields(rpc_path))]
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
            let mut trace_headers = reqwest::header::HeaderMap::new();
            tartan_telemetry::inject_http_context(&mut trace_headers);
            let started = Instant::now();
            let response = client
                .post(&url)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "application/json")
                .headers(trace_headers)
                .bearer_auth(&token)
                .json(body)
                .send()
                .await
                .map_err(|err| {
                    tartan_telemetry::metrics().record_http_client(
                        "namespace-compute",
                        "POST",
                        None,
                        started.elapsed(),
                    );
                    BackendError::Transient(format!(
                        "Namespace RPC {rpc_path} transport error: {err}"
                    ))
                })?;

            let status = response.status();
            tartan_telemetry::metrics().record_http_client(
                "namespace-compute",
                "POST",
                Some(status.as_u16()),
                started.elapsed(),
            );
            let bytes = read_response_bounded(
                response,
                MAX_CONTROL_RESPONSE_BYTES,
                &format!("Namespace RPC {rpc_path}"),
            )
            .await?;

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
        start: (Vec<String>, String),
        command_endpoint: Option<String>,
        bootstrap_env: BTreeMap<String, String>,
    ) -> JoinHandle<()> {
        let (command, target_container_name) = start;
        let client = self.command_client.clone();
        let region_endpoint = self.region_endpoint.clone();
        let command_endpoint = command_endpoint.unwrap_or_else(|| region_endpoint.clone());
        let auth = self.auth.clone();
        let tracker = self.tracker.clone();
        let connect_grace = self.options.command_connect_grace;

        tartan_telemetry::spawn_instrumented(async move {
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
                    let run_payload = RunCommandSyncPayload {
                        instance_id: instance_id.clone(),
                        target_container_name,
                        command: CommandPayload {
                            command,
                            env_vars: EnvVarPayload::list(bootstrap_env),
                        },
                    };
                    let mut give_up_at = None;
                    let mut backoff = FIRST_CONNECT_BACKOFF
                        .min(connect_grace / 10)
                        .max(MIN_CONNECT_BACKOFF);
                    loop {
                        let result = Self::call_rpc::<_, RunCommandSyncResponse>(
                            &client,
                            &command_endpoint,
                            &auth,
                            RPC_RUN_COMMAND_SYNC,
                            &run_payload,
                        )
                        .await;
                        // The answer can be lost after the command arrived. Starting again is
                        // safe: `vm_start.sh` prepares a VM once, and the bootstrap starts an
                        // attempt once.
                        let Err(BackendError::Transient(msg)) = &result else {
                            break result;
                        };
                        let now = tokio::time::Instant::now();
                        if now + backoff >= *give_up_at.get_or_insert(now + connect_grace) {
                            break result;
                        }
                        tracing::warn!(
                            instance_id = %instance_id,
                            error = %msg,
                            "starting the attempt failed; trying again"
                        );
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(MAX_CONNECT_BACKOFF);
                    }
                }
                Err(err) => Err(err),
            };

            // A clean start leaves the build running detached; anything else is an infra error.
            let state = match result {
                Ok(resp) if resp.exit_code == 0 => CommandExecutionState::Started,
                Ok(resp) => {
                    CommandExecutionState::Completed(Err(BackendError::Permanent(format!(
                        "tartan-attempt-bootstrap did not start (exit {}): {}",
                        resp.exit_code,
                        resp.stderr.trim()
                    ))))
                }
                Err(err) => CommandExecutionState::Completed(Err(err)),
            };
            let mut guard = tracker.lock().await;
            guard.commands.insert(instance_id, state);
        })
    }

    async fn list_instances_paginated(
        &self,
        labels: &[(&str, &str)],
    ) -> Result<Vec<InstanceMetadata>, BackendError> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;

        for _ in 0..MAX_LIST_PAGES {
            let mut filter = ListInstancesPayload::equal(labels);
            filter.pagination_cursor = cursor.clone();

            let resp: ListInstancesResponse = Self::call_rpc(
                &self.control_client,
                &self.region_endpoint,
                &self.auth,
                RPC_LIST_INSTANCES,
                &filter,
            )
            .await?;

            all.extend(resp.instances);

            let next_cursor = resp
                .pagination_cursor
                .map(|c| c.trim().to_owned())
                .filter(|c| !c.is_empty());
            match next_cursor {
                Some(next) if Some(next.as_str()) != cursor.as_deref() => {
                    cursor = Some(next);
                }
                _ => break,
            }
        }

        Ok(all)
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
    fn availability(&self) -> RunnerAvailability {
        RunnerAvailability::Enabled
    }

    fn name(&self) -> &'static str {
        "namespace"
    }

    #[tracing::instrument(skip(self, req), fields(repo_id = %req.repo_id, run_id = %req.run_id, attempt_id = %req.attempt_id))]
    async fn create(&self, req: &CreateInstanceRequest) -> Result<InstanceHandle, BackendError> {
        if !names_tag_or_digest(&req.runner_image) {
            return Err(BackendError::Permanent(format!(
                "runner_image {:?} must name a tag or an @sha256 digest",
                req.runner_image
            )));
        }

        let plan = self.build_launch_plan(req)?;

        // Persist launch spec by attempt_id before calling CreateInstance so ambiguous-create
        // recovery (`find_by_attempt` -> `observe`) has the launch spec ready.
        {
            let mut guard = self.tracker.lock().await;
            guard.specs_by_attempt.insert(req.attempt_id.clone(), plan);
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
        if let Some(pool) = req.pool.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            labels.insert(LABEL_POOL.to_owned(), pool.to_owned());
        }

        // Keep container PID 1 in idle standby mode so it never races with `CommandService/RunCommandSync`,
        // which executes `tartan-attempt-bootstrap --spec-b64 ...` strictly once and captures the
        // structured `BootstrapEnvelope` stdout.
        let standby_secs = req.deadline_secs.saturating_add(60);
        let payload = CreateInstancePayload {
            shape: self.options.shape.clone(),
            documented_purpose: DOCUMENTED_PURPOSE.to_owned(),
            deadline: deadline_rfc3339,
            labels,
            network_policy: self.build_network_policy(&req.extra_hosts),
            containers: match self.runner {
                // On a VM the instance has no workload: the attempt is started on the VM itself.
                RunnerPlacement::Vm => Vec::new(),
                RunnerPlacement::Container => vec![ContainerSpecPayload {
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
                    env_vars: Vec::new(),
                    // An image task builds with rootless BuildKit as UID 1000, and rootlesskit must
                    // create a user namespace, which the default container seccomp profile refuses
                    // ("fork/exec /proc/self/exe: operation not permitted"). The task itself stays
                    // unprivileged; the instance is thrown away after the attempt.
                    privileged: true,
                }],
            },
        };

        let response: InstanceResponse = match Self::call_rpc(
            &self.control_client,
            &self.region_endpoint,
            &self.auth,
            RPC_CREATE_INSTANCE,
            &payload,
        )
        .await
        {
            Ok(resp) => resp,
            Err(err) => {
                // Never leak launch specs (and their RegistryLogin.grant) in RAM when CreateInstance fails.
                // Crash / ambiguous-create recovery supplies `launch_req` on `observe()`.
                let mut guard = self.tracker.lock().await;
                guard.specs_by_attempt.remove(&req.attempt_id);
                return Err(err);
            }
        };
        let meta = response.into_metadata();
        if meta.instance_id.trim().is_empty() {
            let mut guard = self.tracker.lock().await;
            guard.specs_by_attempt.remove(&req.attempt_id);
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
            pool: req
                .pool
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        })
    }

    #[tracing::instrument(skip(self), fields(attempt_id))]
    async fn find_by_attempt(
        &self,
        attempt_id: &str,
    ) -> Result<Option<InstanceHandle>, BackendError> {
        let instances = self
            .list_instances_paginated(&[
                (LABEL_MANAGED, "true"),
                (LABEL_FORGE_ID, &self.forge_id),
                (LABEL_ATTEMPT_ID, attempt_id),
            ])
            .await?;

        let found = instances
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

    #[tracing::instrument(skip(self, launch_req), fields(instance_id))]
    async fn observe(
        &self,
        instance_id: &str,
        launch_req: Option<&CreateInstanceRequest>,
    ) -> Result<InstanceObservation, BackendError> {
        // 0. The runner pushed its result to the forge, which hands it back here.
        if let Some(result) = launch_req.and_then(|req| req.runner_result.as_deref()) {
            let phase = match parse_bootstrap_envelope(result) {
                Some(envelope) => envelope_to_phase(&envelope),
                None => InstancePhase::Exited {
                    exit_code: 1,
                    report_bytes: None,
                    timed_out: false,
                    cancelled: false,
                    infra_error: Some("the runner pushed an unreadable result".to_owned()),
                    diagnostics: ExitDiagnostics::default(),
                },
            };
            return Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase,
            });
        }

        // 1. Check if starting the bootstrap failed.
        //    CRITICAL: Peek/clone WITHOUT popping or destroying the result! The ledger must
        //    persist the report to object storage and commit SQLite BEFORE calling `ack_result`
        //    / `reap`, so transient persistence errors never lose a completed build result.
        let finished_cmd = {
            let guard = self.tracker.lock().await;
            match guard.commands.get(instance_id) {
                Some(CommandExecutionState::Completed(res)) => Some(res.clone()),
                _ => None,
            }
        };

        if let Some(cmd_result) = finished_cmd {
            let phase = match cmd_result {
                Ok(resp) => decode_command_response(&resp),
                Err(BackendError::NotFound(reason)) => InstancePhase::Lost { reason },
                Err(err) => InstancePhase::Exited {
                    exit_code: 1,
                    report_bytes: None,
                    timed_out: false,
                    cancelled: false,
                    infra_error: Some(err.to_string()),
                    diagnostics: ExitDiagnostics::default(),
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
            "EXPIRED" | "TIMED_OUT" | "DEADLINE_EXCEEDED" => Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: InstancePhase::Exited {
                    exit_code: 124,
                    report_bytes: None,
                    timed_out: true,
                    cancelled: false,
                    infra_error: None,
                    diagnostics: ExitDiagnostics::default(),
                },
            }),
            "CANCELLED" | "CANCELED" => Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: InstancePhase::Exited {
                    exit_code: 137,
                    report_bytes: None,
                    timed_out: false,
                    cancelled: true,
                    infra_error: None,
                    diagnostics: ExitDiagnostics::default(),
                },
            }),
            "DESTROYED" | "DELETED" | "GONE" | "LOST" => Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: InstancePhase::Lost {
                    reason: meta
                        .termination_reason
                        .unwrap_or_else(|| format!("instance entered status {status_upper}")),
                },
            }),
            "FAILED" | "ERROR" => Ok(InstanceObservation {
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
                    diagnostics: ExitDiagnostics::default(),
                },
            }),
            "COMPLETED" | "EXITED" | "STOPPED" => Ok(InstanceObservation {
                instance_id: instance_id.to_owned(),
                phase: InstancePhase::Exited {
                    exit_code: meta.exit_code.unwrap_or(0),
                    report_bytes: None,
                    timed_out: false,
                    cancelled: false,
                    infra_error: meta.termination_reason,
                    diagnostics: ExitDiagnostics::default(),
                },
            }),
            // "RUNNING" | "READY" | other active states: kick off `RunCommandSync` once if we
            // have the launch spec (either cached in-memory or reconstructed from `launch_req`
            // after a control-plane restart) and haven't already started it.
            _ => {
                let maybe_spec = {
                    let guard = self.tracker.lock().await;
                    if guard.commands.contains_key(instance_id) {
                        None
                    } else {
                        meta.labels
                            .get(LABEL_ATTEMPT_ID)
                            .and_then(|att_id| {
                                guard
                                    .specs_by_attempt
                                    .get(att_id)
                                    .cloned()
                                    .map(|spec| (att_id.clone(), spec))
                            })
                            .map(Ok)
                            .or_else(|| {
                                launch_req.map(|req| {
                                    self.build_launch_plan(req)
                                        .map(|plan| (req.attempt_id.clone(), plan))
                                })
                            })
                    }
                };
                if let Some(plan) = maybe_spec {
                    let (att_id, plan) = plan?;
                    let (args, env) = self.build_bootstrap_invocation(&plan)?;
                    let start = self.start_command(&plan, args);
                    let mut guard = self.tracker.lock().await;
                    if !guard.commands.contains_key(instance_id) {
                        // Drop the in-memory spec once the command task holds its invocation
                        // payload so `RegistryLogin.grant` does not linger in `specs_by_attempt`.
                        guard.specs_by_attempt.remove(&att_id);
                        guard
                            .attempt_by_instance
                            .insert(instance_id.to_owned(), att_id);
                        let task = self.spawn_command_runner(
                            instance_id.to_owned(),
                            start,
                            command_endpoint.clone(),
                            env,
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

    async fn ack_result(&self, instance_id: &str) {
        let mut guard = self.tracker.lock().await;
        if matches!(
            guard.commands.get(instance_id),
            Some(CommandExecutionState::Completed(_) | CommandExecutionState::Started)
        ) {
            guard.commands.remove(instance_id);
        }
        if let Some(attempt_id) = guard.attempt_by_instance.remove(instance_id) {
            guard.specs_by_attempt.remove(&attempt_id);
        }
    }

    async fn cancel(&self, instance_id: &str) -> Result<(), BackendError> {
        self.reap(instance_id).await
    }

    #[tracing::instrument(skip(self), fields(instance_id))]
    async fn runner_log(&self, instance_id: &str) -> Option<String> {
        let read = async {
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
            let endpoint = response
                .command_service_endpoint()
                .unwrap_or_else(|| self.region_endpoint.clone());
            Self::call_rpc::<_, RunCommandSyncResponse>(
                &self.command_client,
                &endpoint,
                &self.auth,
                RPC_RUN_COMMAND_SYNC,
                &RunCommandSyncPayload {
                    instance_id: instance_id.to_owned(),
                    target_container_name: self.runner_container(),
                    command: CommandPayload {
                        command: vec![self.options.bootstrap_bin.clone(), "--print-log".to_owned()],
                        env_vars: Vec::new(),
                    },
                },
            )
            .await
        };
        match tokio::time::timeout(RUNNER_LOG_TIMEOUT, read).await {
            Ok(Ok(response)) => {
                let text = format!("{}{}", response.stdout, response.stderr);
                (!text.trim().is_empty()).then_some(text)
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "could not read the runner's log");
                None
            }
            Err(_) => {
                tracing::warn!("reading the runner's log timed out");
                None
            }
        }
    }

    #[tracing::instrument(skip(self), fields(instance_id))]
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

    #[tracing::instrument(skip(self))]
    async fn list_managed(&self) -> Result<Vec<InstanceHandle>, BackendError> {
        let instances = self
            .list_instances_paginated(&[(LABEL_MANAGED, "true"), (LABEL_FORGE_ID, &self.forge_id)])
            .await?;

        Ok(instances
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

fn validate_egress_target(target: &str) -> Result<String, BackendError> {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.contains("://")
        || trimmed.contains('/')
        || trimmed.contains('?')
        || trimmed.contains('#')
        || trimmed.contains('@')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(BackendError::Permanent(format!(
            "invalid egress_allowlist entry {target:?}: expected host or host:port"
        )));
    }
    let host = if let Some((host, port)) = trimmed.rsplit_once(':') {
        let parsed_port = port.parse::<u16>().map_err(|_| {
            BackendError::Permanent(format!("invalid port in egress_allowlist entry {target:?}"))
        })?;
        if parsed_port == 0 {
            return Err(BackendError::Permanent(format!(
                "egress_allowlist entry {target:?} must specify a non-zero port"
            )));
        }
        host
    } else {
        trimmed
    };
    if host.is_empty() || host.contains(':') {
        return Err(BackendError::Permanent(format!(
            "invalid host in egress_allowlist entry {target:?}"
        )));
    }
    Ok(host.to_owned())
}

fn decode_command_response(resp: &RunCommandSyncResponse) -> InstancePhase {
    if let Some(envelope) = parse_bootstrap_envelope(&resp.stdout) {
        return envelope_to_phase(&envelope);
    }
    let log_tail = (!resp.stderr.trim().is_empty()).then(|| resp.stderr.trim().to_owned());
    if resp.exit_code != 0 {
        return InstancePhase::Exited {
            exit_code: resp.exit_code,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: None,
            diagnostics: ExitDiagnostics {
                log_tail,
                ..ExitDiagnostics::default()
            },
        };
    }
    // Exit 0 without a valid BootstrapEnvelope -> report_bytes: None causes CiLedger to mark report_invalid.
    InstancePhase::Exited {
        exit_code: 0,
        report_bytes: None,
        timed_out: false,
        cancelled: false,
        infra_error: None,
        diagnostics: ExitDiagnostics {
            log_tail,
            report_error: Some("missing BootstrapEnvelope on command stdout".to_owned()),
            ..ExitDiagnostics::default()
        },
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
    let mut diagnostics = ExitDiagnostics {
        log_tail: envelope.log_tail.clone(),
        report_error: envelope.report_error.clone(),
        signal: envelope.signal,
        elapsed_ms: Some(envelope.elapsed_ms),
        report_oversized: envelope.report_oversized,
    };

    if envelope.timed_out {
        return InstancePhase::Exited {
            exit_code: envelope.exit_code,
            report_bytes: None,
            timed_out: true,
            cancelled: false,
            infra_error: None,
            diagnostics,
        };
    }

    // Reject exit 0 if head_sha was not verified by bootstrap.
    if envelope.exit_code == 0 && !envelope.head_sha_verified {
        if diagnostics.report_error.is_none() {
            diagnostics.report_error =
                Some("bootstrap exited 0 without verifying head_sha".to_owned());
        }
        return InstancePhase::Exited {
            exit_code: 0,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: None,
            diagnostics,
        };
    }

    if envelope.report_oversized {
        // Signal oversized report via `ExitDiagnostics::report_oversized` without allocating a
        // dummy 1 MiB Vec in RAM.
        if diagnostics.report_error.is_none() {
            diagnostics.report_error = Some(format!(
                "CI report exceeded maximum {MAX_REPORT_BYTES} bytes"
            ));
        }
        return InstancePhase::Exited {
            exit_code: envelope.exit_code,
            report_bytes: None,
            timed_out: false,
            cancelled: false,
            infra_error: None,
            diagnostics,
        };
    }

    let report_bytes = match envelope.report_bytes_b64.as_deref() {
        Some(b64) => {
            if b64.len() > MAX_REPORT_B64_LEN {
                diagnostics.report_oversized = true;
                diagnostics.report_error = Some(format!(
                    "CI report base64 exceeded maximum {MAX_REPORT_BYTES} bytes"
                ));
                None
            } else {
                match STANDARD.decode(b64.trim()) {
                    Ok(bytes) if bytes.len() <= MAX_REPORT_BYTES => Some(bytes),
                    Ok(_) => {
                        diagnostics.report_oversized = true;
                        diagnostics.report_error = Some(format!(
                            "CI report exceeded maximum {MAX_REPORT_BYTES} bytes"
                        ));
                        None
                    }
                    Err(_) => {
                        diagnostics.report_error =
                            Some("corrupt base64 report payload in BootstrapEnvelope".to_owned());
                        Some(b"{invalid-base64-report".to_vec())
                    }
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
        diagnostics,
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

/// True when `image` names a tag or a `@sha256:` digest. Tags are allowed: the runner image lives
/// in the operator's own registry, and every attempt gets a fresh instance that pulls it anew.
fn names_tag_or_digest(image: &str) -> bool {
    if let Some((name, digest)) = image.rsplit_once("@sha256:") {
        return !name.is_empty()
            && digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
    }
    let last = image.rsplit('/').next().unwrap_or(image);
    matches!(last.split_once(':'), Some((name, tag)) if !name.is_empty() && !tag.is_empty())
        && !image.chars().any(char::is_whitespace)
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

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_config::deployment::NamespaceAuthConfig;
    use tartan_forge::oidc_source::WorkloadAuth;

    #[derive(Debug)]
    struct FixedClock;
    impl Clock for FixedClock {
        fn now_ms(&self) -> i64 {
            1_760_000_000_000
        }
    }

    fn backend_at(url: String) -> NamespaceRunnerBackend {
        let cfg = NamespaceBackendConfig {
            runner: Default::default(),
            region_endpoint: url.clone(),
            iam_endpoint: url,
            tenant_id: "t1".to_owned(),
            egress_allowlist: vec!["code.rawkode.academy:443".to_owned()],
            auth: NamespaceAuthConfig::StaticToken {
                token_env: "UNUSED".to_owned(),
            },
        };
        let clock: Arc<dyn Clock> = Arc::new(FixedClock);
        let auth = Arc::new(
            NamespaceAuth::new(
                &cfg.iam_endpoint,
                &cfg.tenant_id,
                WorkloadAuth::StaticToken {
                    token: "tok".to_owned(),
                },
                clock.clone(),
            )
            .expect("auth"),
        );
        NamespaceRunnerBackend::new(
            "forge-leak-test",
            &cfg,
            auth,
            clock,
            NamespaceBackendOptions::default(),
        )
        .expect("backend")
    }

    fn request_for(project_root: &str) -> CreateInstanceRequest {
        CreateInstanceRequest {
            repo_id: "repo_1".to_owned(),
            run_id: "run_1".to_owned(),
            attempt_id: "att_leak".to_owned(),
            attempt_number: 1,
            project_name: "tartan".to_owned(),
            project_root: project_root.to_owned(),
            pipeline_name: "default".to_owned(),
            clone_url: "https://code.rawkode.academy/org/repo.git".to_owned(),
            ref_name: "refs/heads/main".to_owned(),
            event: "push".to_owned(),
            head_sha: "a".repeat(40),
            base_sha: None,
            no_base_reason: Some("manual".to_owned()),
            runner_image: format!("nscr.io/t1/img@sha256:{}", "0".repeat(64)),
            cuenv_pin: "0.92.0".to_owned(),
            trust_tier: "standard".to_owned(),
            deadline_secs: 600,
            lease_token: "lease_secret_token".to_owned(),
            pool: None,
            runner_result: None,
            extra_hosts: Default::default(),
            inputs: Default::default(),
        }
    }

    #[test]
    fn a_project_at_the_top_of_its_repository_runs_there() {
        let backend = backend_at("http://127.0.0.1:1".to_owned());
        for (project_root, path) in [("", "."), (".", "."), ("projects/api", "projects/api")] {
            let spec = backend.build_launch_spec(&request_for(project_root));
            assert_eq!(spec.project_root, path);
            spec.validate().expect("the runner takes the launch spec");
        }
    }

    #[tokio::test]
    async fn failed_create_cleans_up_specs_by_attempt_without_leaking_grant() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let app = axum::Router::new().route(
            RPC_CREATE_INSTANCE,
            axum::routing::post(|| async {
                (
                    axum::http::StatusCode::TOO_MANY_REQUESTS,
                    axum::Json(serde_json::json!({
                        "code": "resource_exhausted",
                        "message": "quota full"
                    })),
                )
            }),
        );
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let backend = backend_at(format!("http://{addr}"));
        let req = request_for(".");

        let err = backend.create(&req).await.expect_err("quota failure");
        assert!(matches!(err, BackendError::QuotaExceeded(_)));
        let tracker = backend.tracker.lock().await;
        assert!(
            tracker.specs_by_attempt.is_empty(),
            "specs_by_attempt must not leak RegistryLogin.grant on failed CreateInstance"
        );
    }
}
