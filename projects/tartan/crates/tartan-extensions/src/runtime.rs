use std::collections::BTreeSet;
use std::future::Future;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use tracing::Instrument as _;
use wasmtime::component::{Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store, StoreLimitsBuilder};

use crate::bindings::{Extension, ExtensionPre, types};
use crate::host_state::{CallKind, Effect, HostState};
use crate::{ExtensionError, SqlBackend};

/// Interval between WebAssembly epoch increments.
const EPOCH_TICK: Duration = Duration::from_millis(10);

/// Keeps the engine's epoch advancing while any runtime or compiled component exists.
struct EpochTicker {
    stop: Arc<(Mutex<bool>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl EpochTicker {
    fn start(engine: Engine) -> Result<Self> {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let worker_stop = Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name("tartan-wasm-epoch".to_owned())
            .spawn(move || {
                let (lock, cvar) = &*worker_stop;
                let mut stopped = match lock.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                while !*stopped {
                    let (guard, _) = match cvar.wait_timeout(stopped, EPOCH_TICK) {
                        Ok(result) => result,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    stopped = guard;
                    if *stopped {
                        break;
                    }
                    engine.increment_epoch();
                }
            })
            .context("spawn wasm epoch ticker")?;
        Ok(Self {
            stop,
            thread: Mutex::new(Some(handle)),
        })
    }
}

impl Drop for EpochTicker {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.stop;
        let mut stopped = match lock.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        *stopped = true;
        cvar.notify_all();
        drop(stopped);
        let handle = match self.thread.lock() {
            Ok(mut guard) => guard.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

/// Compiles extension components and runs their exports.
#[derive(Clone)]
pub struct ExtensionRuntime {
    engine: Engine,
    linker: Arc<Linker<HostState>>,
    epoch_ticker: Arc<EpochTicker>,
}

/// A compiled component, ready to instantiate. Cloning is cheap.
#[derive(Clone)]
pub struct ExtensionComponent {
    pre: ExtensionPre<HostState>,
    digest: String,
    imports: Arc<BTreeSet<String>>,
    _epoch_ticker: Arc<EpochTicker>,
}

/// Which extension export is being invoked, for selecting manifest-declared limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallEntry {
    /// `init`.
    Init,
    /// `render`.
    Render,
    /// `badges`.
    Badges,
    /// `on-action`.
    Action,
    /// `call-tool`.
    Tool,
    /// `on-event`.
    Event,
    /// `on-timer`.
    Timer,
    /// `gate`.
    Gate,
}

/// The resources one call may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallLimits {
    /// Fuel, roughly one unit per WebAssembly instruction.
    pub fuel: u64,
    /// The most linear memory the instance may grow to, in bytes.
    pub memory_bytes: usize,
    /// Wall-clock time, host calls included.
    pub timeout: Duration,
}

impl CallLimits {
    /// Host ceiling on fuel per call.
    pub const MAX_FUEL: u64 = 2_000_000_000;
    /// Approximate fuel budget per millisecond of declared `*_cpu_ms`.
    pub const FUEL_PER_CPU_MS: u64 = 200_000;
    /// Host floor on linear memory per call (one WebAssembly page).
    pub const MIN_MEMORY_BYTES: usize = 65_536;
    /// Host ceiling on linear memory per call.
    pub const MAX_MEMORY_BYTES: usize = 128 << 20;
    /// Host ceiling on wall-clock duration per call.
    pub const MAX_TIMEOUT: Duration = Duration::from_secs(10);
    /// Host ceiling on WebAssembly table elements per instance.
    pub const MAX_TABLE_ELEMENTS: usize = 10_000;

    /// Clamps `self` to the host's hard resource ceilings and non-zero minimums.
    pub fn clamped(self) -> Self {
        Self {
            fuel: self.fuel.clamp(1, Self::MAX_FUEL),
            memory_bytes: self
                .memory_bytes
                .clamp(Self::MIN_MEMORY_BYTES, Self::MAX_MEMORY_BYTES),
            timeout: self
                .timeout
                .clamp(Duration::from_millis(1), Self::MAX_TIMEOUT),
        }
    }
}

impl Default for CallLimits {
    fn default() -> Self {
        Self {
            fuel: Self::MAX_FUEL,
            memory_bytes: Self::MAX_MEMORY_BYTES,
            timeout: Self::MAX_TIMEOUT,
        }
    }
}

/// What a call returned, and the effects to apply because it succeeded. A call that returns an
/// extension error has no effects.
#[derive(Debug)]
pub struct CallOutcome<T> {
    /// The export's result.
    pub result: Result<T, ExtensionError>,
    /// The effects the call buffered; empty unless `result` is `Ok`.
    pub effects: Vec<Effect>,
    /// Whether the call asked about commits the repository doesn't have, as a gate does for a
    /// push that hasn't arrived.
    pub missing_commits: bool,
}

/// The environment of one call.
pub struct CallEnvironment {
    /// The installation's database.
    pub sql: Arc<dyn SqlBackend>,
    /// The installation's configuration, as JSON.
    pub config: String,
    /// Where the extension is installed, as JSON, for `host.installation`.
    pub installation: String,
    /// The call's limits.
    pub limits: CallLimits,
    /// Names the installation in logs and traces, as `<extension>@<installation>` or just the
    /// extension's id. Metrics use only the extension's id: there is one installation per
    /// project, too many to keep a series for each.
    pub label: String,
    /// Serves the `calls` import; without one, calls are refused.
    pub caller: Option<Arc<dyn crate::ToolCaller>>,
    /// Serves the `git` import; without one, it is refused.
    pub git: Option<Arc<dyn crate::GitAccess>>,
    /// Serves the `builds` import; without one, it is refused.
    pub builds: Option<Arc<dyn crate::BuildAccess>>,
    /// Only supplied for an explicitly permitted write operation.
    pub statements: Option<Arc<dyn crate::StatementVerifier>>,
}

impl ExtensionRuntime {
    /// A runtime with fuel metering, epoch interruption, and asynchronous host calls.
    pub fn new() -> Result<Self> {
        let mut config = Config::new();
        config.wasm_component_model(true);
        config.consume_fuel(true);
        config.epoch_interruption(true);
        let engine = Engine::new(&config)?;
        let epoch_ticker = Arc::new(EpochTicker::start(engine.clone())?);
        let mut linker = Linker::new(&engine);
        Extension::add_to_linker::<HostState, HasSelf<HostState>>(&mut linker, |state| state)?;
        Ok(Self {
            engine,
            linker: Arc::new(linker),
            epoch_ticker,
        })
    }

    /// Compiles a component and checks it fits the `tartan:ext` world.
    pub fn compile(&self, bytes: &[u8]) -> Result<ExtensionComponent> {
        let component = Component::new(&self.engine, bytes)
            .map_err(anyhow::Error::from)
            .context("compile the component")?;
        let imports: BTreeSet<String> = component
            .component_type()
            .imports(&self.engine)
            .map(|(name, _)| name.to_owned())
            .collect();
        let instance_pre = self
            .linker
            .instantiate_pre(&component)
            .map_err(anyhow::Error::from)
            .context("the component does not fit the tartan:ext world")?;
        Ok(ExtensionComponent {
            pre: ExtensionPre::new(instance_pre)?,
            digest: hex::encode(Sha256::digest(bytes)),
            imports: Arc::new(imports),
            _epoch_ticker: Arc::clone(&self.epoch_ticker),
        })
    }
}

impl ExtensionComponent {
    /// The SHA-256 of the component's bytes.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// The component's top-level WIT import names (for the publish-time `import ⊆ permissions`
    /// check).
    pub fn imports(&self) -> &BTreeSet<String> {
        &self.imports
    }

    /// Calls `init`.
    pub async fn init(&self, env: CallEnvironment) -> Result<CallOutcome<()>> {
        self.run_export(env, CallKind::ReadWrite, "init", |extension, store| {
            Box::pin(async move { extension.call_init(store).await })
        })
        .await
    }

    /// Calls `call-tool`.
    pub async fn call_tool(
        &self,
        env: CallEnvironment,
        name: &str,
        args: &str,
        context: &types::SlotContext,
    ) -> Result<CallOutcome<String>> {
        self.call_tool_as(env, name, args, context, CallKind::ReadWrite)
            .await
    }

    /// Calls `call-tool` as a [`CallKind::ReadTool`] call: a tool the manifest declares
    /// `access: "read"` or `readOnly`, or one called by someone who may only read.
    pub async fn call_read_tool(
        &self,
        env: CallEnvironment,
        name: &str,
        args: &str,
        context: &types::SlotContext,
    ) -> Result<CallOutcome<String>> {
        self.call_tool_as(env, name, args, context, CallKind::ReadTool)
            .await
    }

    async fn call_tool_as(
        &self,
        env: CallEnvironment,
        name: &str,
        args: &str,
        context: &types::SlotContext,
        kind: CallKind,
    ) -> Result<CallOutcome<String>> {
        let name = name.to_owned();
        let args = args.to_owned();
        let context = context.clone();
        self.run_export(env, kind, "call-tool", move |extension, store| {
            Box::pin(async move {
                extension
                    .call_call_tool(store, &name, &args, &context)
                    .await
            })
        })
        .await
    }

    /// Calls `render` with the contribution's renderer. It may only read: SQL is read-only,
    /// effects are refused, and calls reach other installations' read tools only, read-only
    /// ([`CallKind::ReadTool`]).
    pub async fn render(
        &self,
        env: CallEnvironment,
        renderer: &str,
        context: &types::SlotContext,
        props: &str,
    ) -> Result<CallOutcome<String>> {
        let renderer = renderer.to_owned();
        let props = props.to_owned();
        let context = context.clone();
        self.run_export(
            env,
            CallKind::ReadTool,
            "render",
            move |extension, store| {
                Box::pin(async move {
                    extension
                        .call_render(store, &renderer, &context, &props)
                        .await
                })
            },
        )
        .await
    }

    /// Calls `gate`, which may only read, as `render` does.
    pub async fn gate(
        &self,
        env: CallEnvironment,
        point: &str,
        input: &str,
        context: &types::SlotContext,
    ) -> Result<CallOutcome<types::GateDecision>> {
        let point = point.to_owned();
        let input = input.to_owned();
        let context = context.clone();
        self.run_export(env, CallKind::ReadTool, "gate", move |extension, store| {
            Box::pin(async move { extension.call_gate(store, &point, &input, &context).await })
        })
        .await
    }

    /// Calls `badges`, which may only read, as `render` does.
    pub async fn badges(
        &self,
        env: CallEnvironment,
        context: &types::SlotContext,
    ) -> Result<CallOutcome<String>> {
        let context = context.clone();
        self.run_export(
            env,
            CallKind::ReadTool,
            "badges",
            move |extension, store| {
                Box::pin(async move { extension.call_badges(store, &context).await })
            },
        )
        .await
    }

    /// Calls `on-action`.
    pub async fn on_action(
        &self,
        env: CallEnvironment,
        action: &str,
        payload: &str,
        context: &types::SlotContext,
    ) -> Result<CallOutcome<String>> {
        let action = action.to_owned();
        let payload = payload.to_owned();
        let context = context.clone();
        self.run_export(
            env,
            CallKind::ReadWrite,
            "on-action",
            move |extension, store| {
                Box::pin(async move {
                    extension
                        .call_on_action(store, &action, &payload, &context)
                        .await
                })
            },
        )
        .await
    }

    /// Calls `on-event`.
    pub async fn on_event(
        &self,
        env: CallEnvironment,
        event: &types::Event,
    ) -> Result<CallOutcome<()>> {
        let event = event.clone();
        self.run_export(
            env,
            CallKind::ReadWrite,
            "on-event",
            move |extension, store| {
                Box::pin(async move { extension.call_on_event(store, &event).await })
            },
        )
        .await
    }

    /// Calls `on-timer`.
    pub async fn on_timer(&self, env: CallEnvironment, key: &str) -> Result<CallOutcome<()>> {
        let key = key.to_owned();
        self.run_export(
            env,
            CallKind::ReadWrite,
            "on-timer",
            move |extension, store| {
                Box::pin(async move { extension.call_on_timer(store, &key).await })
            },
        )
        .await
    }

    async fn run_export<T, F>(
        &self,
        env: CallEnvironment,
        kind: CallKind,
        export: &'static str,
        invoke: F,
    ) -> Result<CallOutcome<T>>
    where
        F: for<'a> FnOnce(
            &'a Extension,
            &'a mut Store<HostState>,
        ) -> std::pin::Pin<
            Box<dyn Future<Output = wasmtime::Result<Result<T, ExtensionError>>> + Send + 'a>,
        >,
    {
        let installation = env.label.clone();
        let extension_id = installation
            .split('@')
            .next()
            .unwrap_or_default()
            .to_owned();
        let limits = env.limits.clamped();
        let initial_fuel = limits.fuel;
        let timeout = limits.timeout;
        let started = Instant::now();
        let span = tracing::info_span!(
            "extension.call",
            otel.name = %format_args!("extension {export}"),
            otel.status_code = tracing::field::Empty,
            extension_id = %extension_id,
            installation = %installation,
            export,
            fuel_consumed = tracing::field::Empty,
            duration_ms = tracing::field::Empty,
            outcome = tracing::field::Empty,
        );
        async {
            let outcome = with_timeout(timeout, async {
                let (mut store, extension) = tartan_telemetry::step(
                    "extension.call",
                    "instantiate",
                    self.instantiate(env, kind),
                )
                .await?;
                let result = invoke(&extension, &mut store).await;
                let remaining_fuel = store.get_fuel().unwrap_or(0);
                Ok((store, result, remaining_fuel))
            })
            .await;
            let elapsed = started.elapsed();
            let current = tracing::Span::current();
            match outcome {
                Ok((store, Ok(result), remaining_fuel)) => {
                    let fuel_consumed = initial_fuel.saturating_sub(remaining_fuel);
                    let outcome_label = if result.is_ok() {
                        "ok"
                    } else {
                        "extension_error"
                    };
                    current.record("fuel_consumed", fuel_consumed);
                    current.record("duration_ms", elapsed.as_millis() as u64);
                    current.record("outcome", outcome_label);
                    tartan_telemetry::metrics().record_extension_call(
                        &extension_id,
                        export,
                        outcome_label,
                        elapsed,
                        fuel_consumed,
                    );
                    Ok(finish(store, result))
                }
                Ok((_store, Err(err), remaining_fuel)) => {
                    let fuel_consumed = initial_fuel.saturating_sub(remaining_fuel);
                    current.record("fuel_consumed", fuel_consumed);
                    current.record("duration_ms", elapsed.as_millis() as u64);
                    current.record("outcome", "trap_or_timeout");
                    current.record("otel.status_code", "ERROR");
                    tartan_telemetry::metrics().record_extension_call(
                        &extension_id,
                        export,
                        "trap_or_timeout",
                        elapsed,
                        fuel_consumed,
                    );
                    Err(err.into())
                }
                Err(error) => {
                    current.record("fuel_consumed", 0_u64);
                    current.record("duration_ms", elapsed.as_millis() as u64);
                    current.record("outcome", "trap_or_timeout");
                    current.record("otel.status_code", "ERROR");
                    tartan_telemetry::metrics().record_extension_call(
                        &extension_id,
                        export,
                        "trap_or_timeout",
                        elapsed,
                        0,
                    );
                    Err(error)
                }
            }
        }
        .instrument(span)
        .await
    }

    async fn instantiate(
        &self,
        env: CallEnvironment,
        kind: CallKind,
    ) -> Result<(Store<HostState>, Extension)> {
        let clamped = env.limits.clamped();
        let limits = StoreLimitsBuilder::new()
            .memory_size(clamped.memory_bytes)
            .table_elements(CallLimits::MAX_TABLE_ELEMENTS)
            .instances(16)
            .tables(16)
            .memories(4)
            .build();
        let mut state = HostState::new(
            env.sql, env.config, kind, limits, env.label, env.caller, env.git,
        );
        state.installation = env.installation;
        state.builds = env.builds;
        state.statements = env.statements;
        let mut store = Store::new(self.pre.engine(), state);
        store.limiter(|state| &mut state.limits);
        store.set_fuel(clamped.fuel)?;
        // Yield to the executor regularly on fuel and on wall-clock epochs so `with_timeout`
        // can interrupt both instantiation and execution promptly.
        store.fuel_async_yield_interval(Some(100_000))?;
        store.set_epoch_deadline(1);
        store.epoch_deadline_async_yield_and_update(1);
        let extension = self.pre.instantiate_async(&mut store).await?;
        Ok((store, extension))
    }
}

async fn with_timeout<T>(timeout: Duration, call: impl Future<Output = Result<T>>) -> Result<T> {
    match tokio::time::timeout(timeout, call).await {
        Ok(result) => result,
        Err(_) => anyhow::bail!("the extension call took longer than {timeout:?}"),
    }
}

fn finish<T>(store: Store<HostState>, result: Result<T, ExtensionError>) -> CallOutcome<T> {
    let state = store.into_data();
    CallOutcome {
        effects: if result.is_ok() {
            state.effects
        } else {
            Vec::new()
        },
        missing_commits: state.missing_commits,
        result,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{CallLimits, ExtensionRuntime};

    #[test]
    fn call_limits_clamp_to_host_bounds() {
        let huge = CallLimits {
            fuel: u64::MAX,
            memory_bytes: usize::MAX,
            timeout: Duration::from_secs(3600),
        }
        .clamped();
        assert_eq!(huge.fuel, CallLimits::MAX_FUEL);
        assert_eq!(huge.memory_bytes, CallLimits::MAX_MEMORY_BYTES);
        assert_eq!(huge.timeout, CallLimits::MAX_TIMEOUT);

        let zero = CallLimits {
            fuel: 0,
            memory_bytes: 0,
            timeout: Duration::ZERO,
        }
        .clamped();
        assert_eq!(zero.fuel, 1);
        assert_eq!(zero.memory_bytes, CallLimits::MIN_MEMORY_BYTES);
        assert_eq!(zero.timeout, Duration::from_millis(1));
    }

    #[test]
    fn runtime_starts_and_stops_epoch_ticker_cleanly() {
        let runtime = ExtensionRuntime::new().expect("runtime");
        drop(runtime);
    }
}
