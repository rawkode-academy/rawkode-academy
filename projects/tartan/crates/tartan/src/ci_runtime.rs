//! Startup wiring for Tartan's native CI runner backend and optional `self_issuer` gateway
//! OIDC endpoints.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use tartan_config::deployment::{
    CiBackendConfig, CiDeploymentConfig, DEFAULT_CI_DEADLINE_SECS, NamespaceAuthConfig,
    OidcTokenProviderConfig,
};
use tartan_forge::Clock;
use tartan_forge::ci::{DisabledRunnerBackend, RunnerBackend};
use tartan_forge::oidc_source::{SelfIssuerOidcSource, WorkloadAuth};
use tartan_runner_namespace::{NamespaceAuth, NamespaceBackendOptions, NamespaceRunnerBackend};

use crate::ci_oidc::{CiSelfIssuerPublic, JobSigner};

/// Wired CI runtime components constructed from `deployment.ci`.
pub struct CiRuntime {
    /// Runner backend installed into `tartan_forge::Services::ci_runner`.
    pub runner: Arc<dyn RunnerBackend>,
    /// Public-only OIDC discovery + JWKS metadata when `self_issuer` is enabled.
    pub self_issuer_public: Option<Arc<CiSelfIssuerPublic>>,
    /// Signs the identity tokens CI jobs ask for, when `self_issuer` is enabled.
    pub job_signer: Option<Arc<JobSigner>>,
    /// Default attempt deadline in seconds (passed to the orphan sweeper).
    pub default_deadline_secs: u64,
}

/// Builds the CI runner backend and optional `self_issuer` public discovery/JWKS state from
/// `deployment.ci` using `env_lookup` for any `*_env` variables. Runners push their results to
/// `public_url` (the forge's own origin).
pub fn build_ci_runtime(
    forge_id: &str,
    public_url: &str,
    ci_config: Option<&CiDeploymentConfig>,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    clock: Arc<dyn Clock>,
) -> Result<CiRuntime> {
    let Some(cfg) = ci_config else {
        return Ok(disabled_runtime(DEFAULT_CI_DEADLINE_SECS));
    };

    match &cfg.backend {
        CiBackendConfig::Disabled => Ok(disabled_runtime(cfg.default_deadline_secs)),
        CiBackendConfig::Namespace(ns_cfg) => {
            let (workload_auth, self_issuer_public, job_signer) = match &ns_cfg.auth {
                NamespaceAuthConfig::Oidc {
                    audience,
                    provider:
                        OidcTokenProviderConfig::SelfIssuer {
                            issuer,
                            subject,
                            key_file_env,
                            ttl_secs,
                        },
                } => {
                    let key_path = env_lookup(key_file_env)
                        .map(|v| v.trim().to_owned())
                        .filter(|v| !v.is_empty())
                        .ok_or_else(|| {
                            anyhow!(
                                "CI self_issuer OIDC provider requires environment variable \
                                 {key_file_env} pointing to a mode-0600 ES256 JWKS file"
                            )
                        })?;
                    let source = Arc::new(SelfIssuerOidcSource::from_jwks_file(
                        issuer.clone(),
                        subject.clone(),
                        Path::new(&key_path),
                        *ttl_secs,
                        clock.clone(),
                    )?);
                    let public = Arc::new(CiSelfIssuerPublic::from_source(&source));
                    let signer = Arc::new(JobSigner::new(source.clone(), audience.clone()));
                    (
                        WorkloadAuth::Oidc {
                            audience: audience.clone(),
                            source,
                        },
                        Some(public),
                        Some(signer),
                    )
                }
                other => (
                    WorkloadAuth::from_config(other, env_lookup, clock.clone())?,
                    None,
                    None,
                ),
            };

            let auth = Arc::new(NamespaceAuth::new(
                ns_cfg.iam_endpoint.clone(),
                ns_cfg.tenant_id.clone(),
                workload_auth,
                clock.clone(),
            )?);
            let backend = NamespaceRunnerBackend::new(
                forge_id,
                ns_cfg,
                auth,
                clock,
                NamespaceBackendOptions {
                    result_base_url: Some(public_url.to_owned()),
                    ..NamespaceBackendOptions::default()
                },
            )?;

            Ok(CiRuntime {
                runner: Arc::new(backend),
                self_issuer_public,
                job_signer,
                default_deadline_secs: cfg.default_deadline_secs,
            })
        }
    }
}

fn disabled_runtime(default_deadline_secs: u64) -> CiRuntime {
    CiRuntime {
        runner: Arc::new(DisabledRunnerBackend),
        self_issuer_public: None,
        job_signer: None,
        default_deadline_secs,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_forge::SystemClock;
    use tartan_forge::ci::{FakeRunnerBackend, RunnerAvailability};

    #[test]
    fn execution_policy_is_independent_of_configuration_presence_and_label() -> Result<()> {
        let configured = CiDeploymentConfig {
            default_deadline_secs: 1_234,
            ..Default::default()
        };
        for config in [None, Some(&configured)] {
            let runtime = build_ci_runtime(
                "test",
                "https://forge.test",
                config,
                &|_| None,
                Arc::new(SystemClock),
            )?;
            assert_eq!(runtime.runner.availability(), RunnerAvailability::Disabled);
            assert_eq!(
                runtime.default_deadline_secs,
                if config.is_some() {
                    1_234
                } else {
                    DEFAULT_CI_DEADLINE_SECS
                }
            );
        }
        let renamed = FakeRunnerBackend::new().with_name(DisabledRunnerBackend.name());
        assert_eq!(renamed.availability(), RunnerAvailability::Enabled);
        Ok(())
    }
}
