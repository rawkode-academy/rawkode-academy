//! The Tartan forge: serves this process's share of the actors, the HTTP gateway and the
//! forge's CUE registry.
//!
//! Configuration comes from the environment:
//!
//! | Variable | Meaning |
//! | --- | --- |
//! | `CUE_REGISTRY` | required: the forge's own registry (its gateway), which every evaluation resolves modules through |
//! | `TARTAN_CONFIG` | required: the deployment configuration (package `forge`), listing `owners` |
//! | `TARTAN_PUBLIC_URL` | required: the browser-facing origin serving the web UI and proxying the gateway's paths to it |
//! | `TARTAN_WEB_DIR` | optional: the built web UI (`web/dist`) for the gateway to serve itself, `index.html` for every app route |
//! | `TARTAN_OAUTH_KEYS_FILE` | required: the web client's private ES256 JWKS, mode 0600 |
//! | `TARTAN_STATE_DIR` | local state; default `$XDG_STATE_HOME/tartan`, else `$HOME/.local/state/tartan` |
//! | `TARTAN_JETSTREAM_URL` | Jetstream's `/subscribe`; empty disables it |
//! | `TARTAN_TRUSTED_PROXIES` | comma-separated CIDRs whose `X-Forwarded-For` gives the client address |
//! | `TARTAN_LISTEN` | the gateway's address, default `127.0.0.1:8080` |
//! | `TARTAN_METRICS_LISTEN` | optional: an address, apart from the gateway's, serving Prometheus metrics: the actor runtime's at `/metrics` and the Git host's at `/git-host/metrics` |
//! | `TARTAN_FORGE_ID` | this forge's id within the Rivet namespace, default `forge` |
//! | `TARTAN_DEV_IDENTITY`, `TARTAN_PLC_URL`, `TARTAN_DEV_HANDLE_RESOLVER` | `dev-identity` builds: the development identity network |
//! | `TARTAN_DEV_LOCALHOST_CLIENT` | `dev-identity` builds: sign in as ATProto's `http://localhost` client |
//! | `TARTAN_WEBHOOK_SECRET` | the key the Git host signs its webhook with |
//! | `TARTAN_GIT_HOST_URL` | the Git host (walgit) base URL |
//! | `TARTAN_GIT_HOST_TOKEN` | optional: the bearer token for the Git host |
//! | `TARTAN_S3_ENDPOINT`, `TARTAN_S3_BUCKET` | the object store for the registry and extension packages |
//! | `TARTAN_S3_ACCESS_KEY`, `TARTAN_S3_SECRET_KEY` | its credentials |
//! | `TARTAN_S3_REGION` | optional, default `us-east-1` |
//! | `TARTAN_SECRETS_KEY` | optional: 32 bytes, base64, sealing the secrets the forge keeps in the object store, such as deploy keys |
//! | `TARTAN_AGENT_NOTES` | only `1` enables MCP attribution and Git notes on gateways and actors. Off by default |
//! | `TARTAN_MCP_GUIDANCE` | optional public operator guidance for every authorized MCP repository context (up to 4096 bytes) |
//! | `TARTAN_MCP_EVENTS_KEY` | optional: 32 bytes, base64, enabling encrypted MCP webhook subscriptions |
//! | `TARTAN_SECRETS_MIGRATE_UNSEALED` | optional: `1` re-seals legacy unsealed secrets in place on read when `TARTAN_SECRETS_KEY` is set |
//! | `TARTAN_ALLOW_UNSEALED_SECRETS` | optional: `1` allows unsealed local secrets outside development when `TARTAN_SECRETS_KEY` is unset |
//! | `RIVET_ENDPOINT`, `RIVET_TOKEN`, `RIVET_NAMESPACE`, `RIVET_POOL` | the Rivet engine and the pool this process serves |
//! | `OTEL_SERVICE_NAME`, `OTEL_EXPORTER_OTLP_ENDPOINT`, `OTEL_EXPORTER_OTLP_PROTOCOL` | optional OpenTelemetry service identity and OTLP exporter configuration |
//! | `TARTAN_LOG_FORMAT` | optional log format (`pretty` or `json`) |

mod supervisor;

use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use object_store::aws::AmazonS3Builder;
use object_store::prefix::PrefixStore;
use object_store::{ClientOptions, ObjectStore};
use rivetkit::client::{Client, ClientConfig};
use rivetkit::{Registry, ServeConfig};
use tartan::branch_updates::GitBranchUpdater;
use tartan::oidc::OidcProviders;
use tartan::remotes::GitRemotes;
use tartan::settings::{self, Settings};
use tartan::{Access, AccessConfig, GatewayState, RegistryStore, SyncTargets, router};
use tartan_atproto::Mode;
use tartan_atproto::fetch::{FetchClient, FetchConfig};
use tartan_atproto::resolver::{ResolverConfig, VerifyingResolver};
use tartan_config::deployment::{self, Deployment, IdentityRef, Readers};
use tartan_extensions::ExtensionRuntime;
use tartan_forge::oidc_source::token_source_from_config;
use tartan_forge::{
    Extensions, GIT_CACHE_MAX_BYTES, GitCache, Services, SystemClock, WalgitClient,
    install_services, register_actors,
};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    let mut telemetry = tartan_telemetry::init(
        tartan_telemetry::TelemetryConfig::from_env("tartan-gateway")
            .with_service_version(env_or("TARTAN_REVISION", env!("CARGO_PKG_VERSION"))),
    )?;

    tartan_telemetry::observe_process();
    let mut tasks = supervisor::Background::default();
    let result = run(&mut tasks).await;
    tasks.finish().await;
    telemetry.shutdown();
    result
}

async fn run(tasks: &mut supervisor::Background) -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    tartan::settings::refuse_arguments(&args).map_err(refuse)?;
    // The CUE evaluator reads CUE_REGISTRY once, from the environment the process starts with,
    // so it cannot be supplied later. Without it, repositories' imports would resolve against
    // the public registry instead of the modules this forge makes available.
    if std::env::var_os("CUE_REGISTRY").is_none_or(|value| value.is_empty()) {
        return Err(refuse(
            "CUE_REGISTRY must name this forge's registry (its gateway, such as \
             127.0.0.1:8080+insecure) so configurations resolve modules through it"
                .to_owned(),
        ));
    }
    let settings =
        settings::from_env(&|name| std::env::var(name).ok(), DEV_COMPILED).map_err(refuse)?;
    let config_path = std::env::var_os("TARTAN_CONFIG").unwrap_or_default();
    let deployment = deployment::load(config_path.as_ref()).inspect_err(|error| {
        tracing::error!(%error, "the deployment configuration (TARTAN_CONFIG) is invalid");
    })?;
    let resolver = identity_resolver(&settings)?;
    for owner in &deployment.owners {
        if let IdentityRef::Did(did) = owner
            && did.is_localhost()
            && !resolver.mode().is_development()
        {
            return Err(refuse(format!(
                "owner {owner} is a localhost DID, which only TARTAN_DEV_IDENTITY=1 accepts"
            )));
        }
    }
    let oidc = Arc::new(
        OidcProviders::new(&deployment.oidc, &|name| std::env::var(name).ok()).map_err(refuse)?,
    );
    if oidc.is_empty() {
        tracing::warn!(
            "auth.oidc lists no OpenID providers: nobody can sign in, and only operator tokens \
             (tt admin token create) reach the API"
        );
    }
    if settings.client.is_none() {
        tracing::info!("TARTAN_OAUTH_KEYS_FILE is unset: people cannot link ATProto identities");
    }
    tracing::info!(
        modules = deployment.modules.len(),
        owners = deployment.owners.len(),
        "deployment configuration read"
    );
    log_read_mode(&deployment.readers);
    tracing::info!(
        "{}",
        settings::participation_mode_line(&deployment.participants)
    );
    tasks.abort_on_stop(log_owners(&resolver, &deployment));

    let listen: SocketAddr = env_or("TARTAN_LISTEN", "127.0.0.1:8080")
        .parse()
        .context("TARTAN_LISTEN")?;
    let webhook_secret = required("TARTAN_WEBHOOK_SECRET")?;
    let git_host = WalgitClient::new(
        &required("TARTAN_GIT_HOST_URL")?,
        std::env::var("TARTAN_GIT_HOST_TOKEN").ok(),
    )
    .with_cache(GitCache::new(
        settings.state_dir.join("git"),
        GIT_CACHE_MAX_BYTES,
    ));
    let s3_endpoint = required("TARTAN_S3_ENDPOINT")?;
    let object_store = AmazonS3Builder::new()
        .with_client_options(store_client_options(STORE_SILENCE))
        .with_endpoint(&s3_endpoint)
        .with_allow_http(allow_http_endpoint(&s3_endpoint))
        .with_bucket_name(required("TARTAN_S3_BUCKET")?)
        .with_region(env_or("TARTAN_S3_REGION", "us-east-1"))
        .with_access_key_id(required("TARTAN_S3_ACCESS_KEY")?)
        .with_secret_access_key(required("TARTAN_S3_SECRET_KEY")?)
        .build()
        .context("the object store")?;
    let links = Arc::new(object_store.clone());
    let store: Arc<dyn ObjectStore> = Arc::new(tartan::measured_store::MeasuredStore::new(
        Arc::new(PrefixStore::new(object_store, STORE_PREFIX)),
    ));
    let non_dev = !resolver.mode().is_development() && !settings.public_url.is_http();
    let secrets: Arc<dyn tartan::secrets::SecretStore> = match &deployment.secrets {
        Some(backend) => tartan::secrets::cloud_store(
            backend,
            &|name| std::env::var(name).ok(),
            Arc::new(SystemClock),
        )
        .context("the secrets backend")?,
        None => Arc::new(build_local_secrets(
            store.clone(),
            &|name| std::env::var(name).ok(),
            non_dev,
        )?),
    };
    tracing::info!(backend = secrets.kind(), "secrets backend");
    let mut files =
        tartan::extension_files::ExtensionFiles::new(store.clone()).with_links(links, STORE_PREFIX);
    if let Some(config) = &deployment.file_signing {
        let identity = token_source_from_config(
            &config.identity,
            &|name| std::env::var(name).ok(),
            Arc::new(SystemClock),
        )
        .context("the file signing workload identity")?;
        files = files.with_signer(Arc::new(tartan::extension_files::KmsSigner::new(
            config, identity,
        )?));
    } else if !non_dev {
        // Local signing is available only when a development forge has no configured signer.
        files = files.with_signer(Arc::new(tartan::extension_files::LocalSigner::new(
            store.clone(),
            secrets.clone(),
        )));
    }
    let registry = RegistryStore::new(store.clone());
    // The registry serves the listed modules it already holds from the moment it listens.
    registry.list(
        deployment
            .modules
            .iter()
            .map(|m| (m.path.as_str(), m.version.as_str())),
    );
    let extensions = Arc::new(Extensions::new(ExtensionRuntime::new()?, store.clone()));
    let forge_id = env_or("TARTAN_FORGE_ID", "forge");
    let clock: Arc<dyn tartan_forge::Clock> = Arc::new(SystemClock);
    if let Some(auth) = &deployment.telemetry {
        let source = token_source_from_config(
            &auth.identity,
            &|name| std::env::var(name).ok(),
            clock.clone(),
        )
        .map_err(|error| refuse(format!("telemetry.identity: {error:#}")))?;
        tasks.abort_on_stop(tokio::spawn(tartan::telemetry_auth::keep_signed_in(
            source,
            auth.audience.clone(),
            clock.clone(),
        )));
    }
    let ci_runtime = tartan::ci_runtime::build_ci_runtime(
        &forge_id,
        settings.public_url.origin(),
        deployment.ci.as_ref(),
        &|name| std::env::var(name).ok(),
        clock.clone(),
    )
    .map_err(|error| refuse(format!("CI backend configuration error: {error:#}")))?;
    if ci_runtime.runner.availability().is_enabled() {
        tracing::info!(
            backend = ci_runtime.runner.name(),
            self_issuer = ci_runtime.self_issuer_public.is_some(),
            default_deadline_secs = ci_runtime.default_deadline_secs,
            "native CI runner backend enabled"
        );
    }
    install_services(Services {
        forge_id,
        inventory_repository: deployment.inventory_repository.clone(),
        git_host: Arc::new(git_host),
        public_url: settings.public_url.origin().to_owned(),
        extensions: extensions.clone(),
        clock: clock.clone(),
        owners: deployment.owners.clone(),
        readers: deployment.readers.clone(),
        participants: deployment.participants.clone(),
        resolver: resolver.clone(),
        identity_limits: tartan_forge::IdentityLimits::default(),
        objects: store,
        state_dir: settings.state_dir.clone(),
        branch_updater: Arc::new(GitBranchUpdater::new(&settings.state_dir)),
        remotes: Arc::new(GitRemotes::new(
            secrets,
            deployment.mirror_known_hosts.clone(),
            &settings.state_dir,
        )),
        ci_runner: ci_runtime.runner.clone(),
        ci_config: deployment.ci.clone(),
    })?;

    let serve_config = ServeConfig::from_env()?;
    // A remote engine has no pool for this process until it is created (rivetkit only does
    // that for an engine on this machine).
    tartan::engine_pool::ensure(
        &serve_config.endpoint,
        serve_config.token.as_deref(),
        &serve_config.namespace,
        &serve_config.pool_name,
        MIGRATE_DEADLINE,
    )
    .await?;
    let client = Client::new(
        ClientConfig::new(&serve_config.endpoint)
            .token_opt(serve_config.token.clone())
            .namespace(&serve_config.namespace)
            .pool_name(&serve_config.pool_name),
    );

    let shutdown = tasks.shutdown.clone();
    if let Some(listen) = std::env::var("TARTAN_METRICS_LISTEN")
        .ok()
        .filter(|value| !value.is_empty())
    {
        let listen = listen.parse().context("TARTAN_METRICS_LISTEN")?;
        tasks.track(
            tartan::prometheus::serve(listen, &required("TARTAN_GIT_HOST_URL")?, shutdown.clone())
                .await?,
        );
    }
    let state = GatewayState {
        client: client.clone(),
        access: Arc::new({
            let mut access = Access::new(AccessConfig {
                public_url: settings.public_url.clone(),
                client: settings.client.clone(),
                oidc,
                resolver,
                owners: deployment.owners.clone(),
                readers: deployment.readers.clone(),
                participants: deployment.participants.clone(),
                trusted_proxies: settings.trusted_proxies.clone(),
                clock: Arc::new(SystemClock),
            });
            let repo = std::env::var("TARTAN_MCP_REPO").ok();
            if repo.is_some() || std::env::var_os("TARTAN_MCP_REDIRECT_URI").is_some() {
                access.enable_mcp(repo.as_deref(), &std::env::var("TARTAN_MCP_REDIRECT_URI")?)?;
                if let Some(text) = std::env::var_os("TARTAN_MCP_GUIDANCE") {
                    access.set_mcp_guidance(
                        text.to_str().context("TARTAN_MCP_GUIDANCE must be UTF-8")?,
                    )?;
                }
                if let Ok(key) = std::env::var("TARTAN_MCP_EVENTS_KEY") {
                    access.enable_mcp_webhooks(&key)?;
                }
            }
            access
        }),
        webhook_secret: Arc::from(webhook_secret.into_bytes()),
        registry: registry.clone(),
        tree: Arc::default(),
        web_dir: settings.web_dir.as_deref().map(Arc::from),
        imports: Arc::new(tartan::import::Imports::default().with_shutdown(shutdown.clone())),
        ci_self_issuer: ci_runtime.self_issuer_public.clone(),
        ci_job_signer: ci_runtime.job_signer.clone(),
        refused_crawlers: deployment.refused_crawlers.clone().into(),
        files,
    };
    let orphan_sweeper = if ci_runtime.runner.availability().is_enabled() {
        Some(tartan::ci_sweeper::spawn_orphan_sweeper(
            ci_runtime.runner.clone(),
            client.clone(),
            clock,
            ci_runtime.default_deadline_secs,
            tartan::ci_sweeper::DEFAULT_ORPHAN_SWEEP_INTERVAL,
            shutdown.clone(),
        ))
    } else {
        None
    };
    // Jetstream turns identity, account and signature-record events into re-checks (design
    // D10); an empty TARTAN_JETSTREAM_URL disables it, leaving the 6-hourly sweep.
    let jetstream_task = match &settings.jetstream_url {
        Some(url) => {
            let (_, handle) = tartan::jetstream::spawn_with_handle(
                client.clone(),
                tartan::jetstream::JetstreamOptions::new(url),
                shutdown.clone(),
            );
            Some(handle)
        }
        None => {
            tracing::info!("Jetstream is disabled (TARTAN_JETSTREAM_URL is empty)");
            None
        }
    };

    for task in [orphan_sweeper, jetstream_task].into_iter().flatten() {
        tasks.track(task);
    }
    let mut actor_registry = Registry::new();
    register_actors(&mut actor_registry);
    let actors = tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            actor_registry
                .serve_with_config(serve_config, shutdown)
                .await
                .context("actor host")
        }
    });
    let drain = CancellationToken::new();
    let gateway_stop = drain.clone();
    let start = async {
        // An org-based forge becomes a tree before the gateway serves anything (design D5).
        let migrated = migrate(&client).await?;
        if migrated.groups > 0 {
            tracing::info!(
                groups = migrated.groups,
                repos = migrated.repos,
                "migrated orgs to groups"
            );
        }

        let listener = tokio::net::TcpListener::bind(listen)
            .await
            .with_context(|| format!("bind {listen}"))?;
        tracing::info!(%listen, public_url = settings.public_url.origin(), "tartan gateway listening");

        // The registry serves what it already holds while the sync copies what is missing.
        // Repositories apply their configurations once the sync has finished.
        let sync_task = tartan_telemetry::spawn_instrumented({
            let shutdown = shutdown.clone();
            async move {
                let targets = SyncTargets {
                    registry: &registry,
                    client: &client,
                    extensions: &extensions,
                };
                let report = targets.sync_with_cancel(&deployment, &shutdown).await;
                for problem in report.unreachable.iter().chain(&report.mismatched) {
                    tracing::warn!(module = %problem.module, reason = %problem.reason, "module not synced");
                }
                for problem in &report.refused {
                    tracing::warn!(module = %problem.module, reason = %problem.reason, "package not available");
                }
                tracing::info!(
                    copied = ?report.copied,
                    unchanged = ?report.unchanged,
                    registered = ?report.registered,
                    "modules synced"
                );
            }
        });
        tasks.track(sync_task);

        if let Some(webhooks) = tartan::spawn_mcp_webhooks(state.clone(), shutdown.clone()) {
            tasks.track(webhooks);
        }
        let gateway = axum::serve(
            listener,
            router(state).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(gateway_stop.cancelled_owned());
        Ok(async move { gateway.await.context("gateway") })
    };
    supervisor::serve(
        actors,
        start,
        shutdown_signal(),
        drain,
        shutdown.clone(),
        supervisor::GRACE,
    )
    .await
}

/// Waits for `SIGINT` (Ctrl-C) or `SIGTERM` (container/Fly stop signal).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(error) => {
                tracing::warn!(%error, "could not install SIGTERM handler");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

/// Builds the forge's object-store [`tartan::secrets::ObjectSecrets`] according to
/// `TARTAN_SECRETS_KEY`, `TARTAN_SECRETS_MIGRATE_UNSEALED`, and `TARTAN_ALLOW_UNSEALED_SECRETS`.
fn build_local_secrets(
    store: Arc<dyn ObjectStore>,
    env: &dyn Fn(&str) -> Option<String>,
    non_dev: bool,
) -> Result<tartan::secrets::ObjectSecrets> {
    let key = env(tartan::secrets::KEY_VARIABLE);
    let migrate_unsealed = env(tartan::secrets::MIGRATE_UNSEALED_VARIABLE).as_deref() == Some("1");
    let secrets = tartan::secrets::ObjectSecrets::new(store, key.as_deref())?
        .with_migrate_unsealed(migrate_unsealed);
    if !secrets.sealed() {
        if migrate_unsealed {
            tracing::warn!(
                "{}=1 is set without {}; unsealed secret migration is inactive",
                tartan::secrets::MIGRATE_UNSEALED_VARIABLE,
                tartan::secrets::KEY_VARIABLE
            );
        }
        let allow_unsealed = env("TARTAN_ALLOW_UNSEALED_SECRETS").as_deref() == Some("1");
        if non_dev && !allow_unsealed {
            return Err(refuse(format!(
                "{} must be set outside development so forge secrets are sealed \
                 (set TARTAN_ALLOW_UNSEALED_SECRETS=1 to override)",
                tartan::secrets::KEY_VARIABLE
            )));
        }
        tracing::warn!(
            "{} is not set, so the secrets the forge keeps (deploy keys) are stored unsealed",
            tartan::secrets::KEY_VARIABLE
        );
    } else if secrets.migrates_unsealed() {
        tracing::warn!(
            "{}=1 is active: legacy unsealed secrets will be re-sealed in place on read; \
             unset {} once all secrets have been migrated",
            tartan::secrets::MIGRATE_UNSEALED_VARIABLE,
            tartan::secrets::MIGRATE_UNSEALED_VARIABLE
        );
    }
    Ok(secrets)
}

/// How long the object store may go without answering, or without sending more of an answer.
const STORE_SILENCE: std::time::Duration = std::time::Duration::from_secs(30);

/// Limits silence, not the whole answer: a large blob is read only as fast as its client takes
/// it, which can be minutes.
fn store_client_options(silence: std::time::Duration) -> ClientOptions {
    ClientOptions::new()
        .with_timeout_disabled()
        .with_read_timeout(silence)
}

/// Only allow plain HTTP to S3 when the configured endpoint explicitly uses the `http://` scheme.
fn allow_http_endpoint(endpoint: &str) -> bool {
    reqwest::Url::parse(endpoint.trim()).is_ok_and(|url| url.scheme() == "http")
}

/// What the forge's paths start with in the bucket.
const STORE_PREFIX: &str = "tartan";

/// Whether this build has the `dev-identity` feature.
const DEV_COMPILED: bool = cfg!(feature = "dev-identity");

/// Logs a startup refusal and turns it into the error `main` exits with.
fn refuse(message: String) -> anyhow::Error {
    tracing::error!("{message}");
    anyhow::anyhow!(message)
}

/// The identity resolver: `plc.directory` and DNS, or, in a `dev-identity` build run with
/// `TARTAN_DEV_IDENTITY=1`, the development PLC directory and handle resolver.
fn identity_resolver(settings: &Settings) -> Result<VerifyingResolver> {
    #[cfg(feature = "dev-identity")]
    if let Some((plc, handles)) = &settings.dev_resolver {
        let config = ResolverConfig::development(plc, handles);
        let fetch = FetchClient::new(FetchConfig::new(Mode::Development))?;
        return Ok(VerifyingResolver::new(fetch, config));
    }
    let _ = settings;
    let fetch = FetchClient::new(FetchConfig::new(Mode::Production))?;
    let config = ResolverConfig::production().context("the system DNS configuration")?;
    Ok(VerifyingResolver::new(fetch, config))
}

/// Logs who may read (design D13).
fn log_read_mode(readers: &Readers) {
    tracing::info!("{}", settings::read_mode_line(readers));
}

/// Logs each owner, and each owner DID with its handle, resolved in the background so a PLC
/// directory or PDS that is down never delays startup (design D13).
fn log_owners(
    resolver: &VerifyingResolver,
    deployment: &Deployment,
) -> tokio::task::JoinHandle<()> {
    let resolver = resolver.clone();
    let owners: Vec<String> = deployment
        .owners
        .iter()
        .filter_map(|owner| match owner {
            IdentityRef::Did(did) => Some(did.as_str().to_owned()),
            other => {
                tracing::info!(reference = %other, "owner");
                None
            }
        })
        .collect();
    tartan_telemetry::spawn_instrumented(async move {
        for owner in owners {
            let handle = match tartan_atproto::did::Did::parse(&owner, resolver.mode()) {
                Ok(did) => match resolver.resolve_did(&did).await {
                    Ok(resolved) => resolved
                        .identity
                        .and_then(|identity| identity.handle)
                        .unwrap_or_else(|| "unresolved".to_owned()),
                    Err(_) => "unresolved".to_owned(),
                },
                Err(_) => "unresolved".to_owned(),
            };
            tracing::info!(did = %owner, %handle, "owner");
        }
    })
}

fn required(name: &str) -> Result<String> {
    std::env::var(name).with_context(|| format!("{name} must be set"))
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| default.to_owned())
}

/// How long startup waits for the Rivet engine and the forge's actors. An engine with data
/// to recover on a small machine (a throttled shared CPU) can take minutes to listen.
const MIGRATE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(300);

/// Runs the forge's migration, retrying while the engine and the actors are still starting.
async fn migrate(client: &Client) -> Result<tartan_forge::MigrationReport> {
    let started = std::time::Instant::now();
    let mut delay = std::time::Duration::from_millis(250);
    loop {
        let attempt = async {
            tartan_forge::forge_handle(client)?
                .send(tartan_forge::Migrate::default())
                .await
        };
        match attempt.await {
            Ok(report) => return Ok(report),
            Err(error) if started.elapsed() + delay < MIGRATE_DEADLINE => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    ?delay,
                    waited = ?started.elapsed(),
                    "could not migrate the forge yet; trying again"
                );
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(std::time::Duration::from_secs(10));
            }
            Err(error) => return Err(error.context("migrate the forge to groups")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Owners are resolved in the background: startup does not wait for an unreachable PLC
    /// directory.
    #[tokio::test]
    async fn owner_resolution_never_delays_startup() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("address");
        // A PLC directory that accepts connections and never answers.
        std::thread::spawn(move || {
            let _held: Vec<_> = listener.incoming().take(4).collect();
            std::thread::sleep(Duration::from_secs(60));
        });
        let plc = format!("http://{address}");
        let fetch = FetchClient::new(FetchConfig::new(Mode::Development)).expect("client");
        let resolver = VerifyingResolver::new(fetch, ResolverConfig::development(&plc, &plc));
        let deployment = Deployment {
            owners: vec!["did:plc:abcdefghijklmnopqrstuvwx".parse().expect("a DID")],
            ..Deployment::default()
        };
        let started = Instant::now();
        let logging = log_owners(&resolver, &deployment);
        assert!(started.elapsed() < Duration::from_millis(100));
        assert!(
            !logging.is_finished(),
            "the lookup is still waiting on the directory"
        );
        logging.abort();
    }

    /// A store whose object `name` arrives in five pieces, 100 ms apart, and then ends or stalls.
    async fn slow_store(stalls: bool) -> impl ObjectStore {
        use axum::body::{Body, Bytes};
        use futures_util::StreamExt as _;

        let object = move || async move {
            let pieces = futures_util::stream::iter(0..5).then(|_| async {
                tokio::time::sleep(Duration::from_millis(100)).await;
                Ok::<_, std::io::Error>(Bytes::from_static(b"piece"))
            });
            let rest = futures_util::stream::pending();
            let body = if stalls {
                Body::from_stream(pieces.chain(rest))
            } else {
                Body::from_stream(pieces)
            };
            let size = if stalls { "30" } else { "25" };
            (
                [
                    ("content-length", size),
                    ("etag", "\"one\""),
                    ("last-modified", "Sat, 26 Dec 2026 12:00:00 GMT"),
                ],
                body,
            )
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let routes = axum::Router::new().fallback(axum::routing::get(object));
        tokio::spawn(async move { axum::serve(listener, routes).await });
        AmazonS3Builder::new()
            .with_client_options(store_client_options(Duration::from_millis(300)))
            .with_endpoint(format!("http://{address}"))
            .with_allow_http(true)
            .with_bucket_name("forge")
            .with_access_key_id("id")
            .with_secret_access_key("secret")
            .with_retry(object_store::RetryConfig {
                max_retries: 0,
                ..object_store::RetryConfig::default()
            })
            .build()
            .expect("a store")
    }

    #[tokio::test]
    async fn a_slow_answer_from_the_store_is_read_to_its_end() {
        use object_store::ObjectStoreExt as _;

        let object = slow_store(false).await.get(&"blob".into()).await;
        let read = object.expect("an answer").bytes().await.expect("all of it");
        assert_eq!(read.len(), 25);
    }

    #[tokio::test]
    async fn an_answer_from_the_store_that_stalls_is_given_up() {
        use object_store::ObjectStoreExt as _;

        let object = slow_store(true).await.get(&"blob".into()).await;
        let read =
            tokio::time::timeout(Duration::from_secs(10), object.expect("an answer").bytes());
        assert!(read.await.expect("no endless wait").is_err());
    }

    #[test]
    fn s3_allow_http_is_only_enabled_for_http_endpoints() {
        assert!(allow_http_endpoint("http://127.0.0.1:9000"));
        assert!(allow_http_endpoint("http://minio.local:9000"));
        assert!(!allow_http_endpoint("https://r2.cloudflarestorage.com"));
        assert!(!allow_http_endpoint("not-a-url"));
    }

    #[test]
    fn local_secrets_policy_preserves_rollout_safety() {
        const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
        let store: Arc<dyn ObjectStore> = Arc::new(object_store::memory::InMemory::new());
        let env_from = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };

        // Production without key or override is refused.
        assert!(build_local_secrets(store.clone(), &env_from(&[]), true).is_err());
        // Production with migration flag alone (no key, no allow_unsealed) is still refused.
        assert!(
            build_local_secrets(
                store.clone(),
                &env_from(&[("TARTAN_SECRETS_MIGRATE_UNSEALED", "1")]),
                true
            )
            .is_err()
        );
        // Existing production with TARTAN_ALLOW_UNSEALED_SECRETS=1 keeps working.
        let unsealed = build_local_secrets(
            store.clone(),
            &env_from(&[("TARTAN_ALLOW_UNSEALED_SECRETS", "1")]),
            true,
        )
        .expect("allow unsealed");
        assert!(!unsealed.sealed());
        assert!(!unsealed.migrates_unsealed());
        // Setting TARTAN_SECRETS_KEY defaults to strict sealed mode.
        let strict = build_local_secrets(
            store.clone(),
            &env_from(&[("TARTAN_SECRETS_KEY", KEY)]),
            true,
        )
        .expect("strict sealed");
        assert!(strict.sealed());
        assert!(!strict.migrates_unsealed());
        // Explicit opt-in enables in-place migration while sealed.
        let migrating = build_local_secrets(
            store,
            &env_from(&[
                ("TARTAN_SECRETS_KEY", KEY),
                ("TARTAN_SECRETS_MIGRATE_UNSEALED", "1"),
            ]),
            true,
        )
        .expect("migrating");
        assert!(migrating.sealed());
        assert!(migrating.migrates_unsealed());
    }
}
