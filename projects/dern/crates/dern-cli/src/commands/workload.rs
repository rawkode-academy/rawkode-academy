//! `dern workload ...`: OIDC workload identity federation, ephemeral bundle
//! issuance, Kubernetes External Secrets manifests, and webhook secret provider.

use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_core::encoding::b64;
use dern_core::env_policy::validate_env;
use dern_core::ports::{Clock as _, SystemClock};
use dern_core::vault::VaultRef;
use dern_core::workload::{
    DEFAULT_CLOCK_SKEW_SECS, JwkSet, K8sExternalSecretConfig, K8sSecretKeyMapping,
    MAX_CLOCK_SKEW_SECS, MAX_JWT_BYTES, OidcVerificationOptions, WorkloadPolicy,
    render_k8s_external_secret_yaml, render_k8s_secret_store_yaml, render_secret_provider_response,
    verify_oidc_jwt,
};
use zeroize::{Zeroize as _, Zeroizing};

use crate::context::{
    Ctx, parse_duration, print_json, resolve_vault, sanitize_terminal,
    sanitize_terminal_keep_newlines, write_private_atomic,
};

const MAX_POLICY_BYTES: usize = 1024 * 1024;

/// OIDC workload federation and Kubernetes External Secrets subcommands (`dern workload ...`).
#[derive(Subcommand)]
pub enum WorkloadCommand {
    /// Verify an OIDC JWT (`RS256` / `ES256`) against a pinned JWKS without network IO.
    #[command(name = "verify-jwt", visible_alias = "verify-oidc")]
    VerifyJwt {
        /// Path to OIDC JWT file, or `-` for stdin (falls back to `DERN_OIDC_TOKEN`).
        #[arg(long = "token-file")]
        token_file: Option<PathBuf>,
        /// Raw OIDC JWT (prefer `--token-file` or `DERN_OIDC_TOKEN` to avoid `argv` exposure).
        #[arg(long, conflicts_with = "token_file")]
        token: Option<String>,
        /// Path to pinned JSON Web Key Set (`jwks.json`).
        #[arg(long)]
        jwks: PathBuf,
        /// Required exact OIDC issuer (`iss`).
        #[arg(long)]
        issuer: String,
        /// Required audience (`aud`).
        #[arg(long)]
        audience: String,
        /// Optional glob pattern (`*` / `?`) required for `sub`.
        #[arg(long = "subject-pattern")]
        subject_pattern: Option<String>,
        /// Clock skew allowance in seconds (`0..=300`, default 60).
        #[arg(long = "clock-skew", default_value_t = DEFAULT_CLOCK_SKEW_SECS)]
        clock_skew: u64,
        /// Require the `nbf` claim to be present.
        #[arg(long = "require-nbf")]
        require_nbf: bool,
    },
    /// Verify an OIDC JWT against a workload policy and issue a scoped ephemeral machine bundle.
    #[command(name = "issue-bundle")]
    IssueBundle {
        /// Path to `WorkloadPolicy` JSON file.
        #[arg(long)]
        policy: PathBuf,
        /// Path to pinned JWKS JSON file.
        #[arg(long)]
        jwks: PathBuf,
        /// Target vault name or reference.
        #[arg(long)]
        vault: String,
        /// Path to OIDC JWT file, or `-` for stdin (falls back to `DERN_OIDC_TOKEN`).
        #[arg(long = "token-file")]
        token_file: Option<PathBuf>,
        /// Raw OIDC JWT (prefer `--token-file` or `DERN_OIDC_TOKEN`).
        #[arg(long, conflicts_with = "token_file")]
        token: Option<String>,
        /// Optional requested bundle TTL (e.g. `15m`, `300s`), capped by policy `maxTtlSecs`.
        #[arg(long)]
        ttl: Option<String>,
        /// Output file path for the sealed ephemeral `Bundle` JSON (`0600`).
        #[arg(long = "out-bundle")]
        out_bundle: PathBuf,
        /// Optional output file path for the ephemeral `MachineKeyFile` (`0600`, usable with `dern machine run --key`).
        #[arg(long = "out-machine-key")]
        out_machine_key: Option<PathBuf>,
    },
    /// Render Kubernetes External Secrets Operator (`SecretStore` + `ExternalSecret`) YAML manifests.
    #[command(name = "k8s-manifest")]
    K8sManifest {
        /// Target Kubernetes namespace (RFC 1123 label).
        #[arg(long)]
        namespace: String,
        /// `ExternalSecret` resource name.
        #[arg(long = "external-secret-name", default_value = "dern-secrets")]
        external_secret_name: String,
        /// `SecretStore` resource name.
        #[arg(long = "secret-store-name", default_value = "dern-secret-store")]
        secret_store_name: String,
        /// Target Kubernetes `Secret` name created by ESO.
        #[arg(long = "target-secret-name")]
        target_secret_name: String,
        /// ESO refresh interval (for example `15m` or `1h`).
        #[arg(long = "refresh-interval", default_value = "15m")]
        refresh_interval: String,
        /// Target Dern vault (`at:space/...` or vault name when keyring is available).
        #[arg(long)]
        vault: String,
        /// Webhook secret provider URL (`https://...`, or loopback `http://`).
        #[arg(long = "provider-url")]
        provider_url: String,
        /// Kubernetes `ServiceAccount` name whose projected OIDC token authenticates requests.
        #[arg(long = "service-account")]
        service_account: String,
        /// Optional OIDC audience configured on the projected token.
        #[arg(long = "oidc-audience")]
        oidc_audience: Option<String>,
        /// Key mapping `SECRET_KEY=REMOTE_KEY` or `SECRET_KEY=REMOTE_KEY:PROPERTY` (repeatable; defaults to `dataFrom` extract).
        #[arg(long = "key")]
        keys: Vec<String>,
        /// Render only the `SecretStore` CRD without `ExternalSecret`.
        #[arg(long = "store-only")]
        store_only: bool,
        /// Optional output file path (written atomically with mode 0600).
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
    },
    /// Authenticate an OIDC JWT and render a Kubernetes ESO webhook JSON response (`$.data`).
    #[command(name = "secret-provider")]
    SecretProvider {
        /// Path to `WorkloadPolicy` JSON file.
        #[arg(long)]
        policy: PathBuf,
        /// Path to pinned JWKS JSON file.
        #[arg(long)]
        jwks: PathBuf,
        /// Target vault name or reference.
        #[arg(long)]
        vault: String,
        /// Path to OIDC JWT file, or `-` for stdin (falls back to `DERN_OIDC_TOKEN`).
        #[arg(long = "token-file")]
        token_file: Option<PathBuf>,
        /// Raw OIDC JWT (prefer `--token-file` or `DERN_OIDC_TOKEN`).
        #[arg(long, conflicts_with = "token_file")]
        token: Option<String>,
        /// Restrict returned `data` keys to these names (repeatable; returns all vault env keys if omitted).
        #[arg(long = "key")]
        keys: Vec<String>,
        /// Optional requested TTL (e.g. `15m`).
        #[arg(long)]
        ttl: Option<String>,
        /// Optional output file path (written atomically with mode 0600).
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
    },
}

/// Runs `dern workload ...`.
#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across four workload actions
pub async fn run(ctx: &Ctx, cmd: WorkloadCommand) -> Result<i32> {
    match cmd {
        WorkloadCommand::VerifyJwt {
            token_file,
            token,
            jwks,
            issuer,
            audience,
            subject_pattern,
            clock_skew,
            require_nbf,
        } => {
            if clock_skew > MAX_CLOCK_SKEW_SECS {
                bail!("--clock-skew must be <= {MAX_CLOCK_SKEW_SECS} seconds");
            }
            let jwt = read_jwt_input(token_file.as_deref(), token.as_deref())?;
            let jwk_set = load_jwks(&jwks)?;
            let mut opts = OidcVerificationOptions::new(issuer, audience, SystemClock.now());
            opts.expected_subject_pattern = subject_pattern;
            opts.clock_skew_secs = clock_skew;
            opts.require_nbf = require_nbf;

            let claims = verify_oidc_jwt(&jwt, &jwk_set, &opts)?;
            if ctx.is_json() {
                print_json(&serde_json::to_value(&claims)?)?;
            } else {
                println!(
                    "Verified OIDC JWT: iss={}  sub={}  aud={}  exp={}",
                    sanitize_terminal(&claims.iss),
                    sanitize_terminal(&claims.sub),
                    sanitize_terminal(&claims.aud.join(",")),
                    claims.exp,
                );
            }
            Ok(0)
        }
        WorkloadCommand::IssueBundle {
            policy,
            jwks,
            vault,
            token_file,
            token,
            ttl,
            out_bundle,
            out_machine_key,
        } => {
            let pol = load_policy(&policy)?;
            let jwk_set = load_jwks(&jwks)?;
            let jwt = read_jwt_input(token_file.as_deref(), token.as_deref())?;
            let requested_ttl = ttl.as_deref().map(parse_duration).transpose()?;

            let (engine, _) = ctx.engine().await?;
            let vref = resolve_vault(&engine, &vault).await?;
            let issued = engine
                .issue_workload_bundle(&pol, &jwt, &jwk_set, &vref, requested_ttl)
                .await?;

            let bundle_json = Zeroizing::new(serde_json::to_vec_pretty(&issued.bundle)?);
            write_private_atomic(&out_bundle, &bundle_json)?;

            let mut machine_key_path_str: Option<String> = None;
            if let Some(key_path) = out_machine_key {
                let keys = issued
                    .machine_keys
                    .as_ref()
                    .context("issued bundle did not include ephemeral machine keys")?;
                let encoded = Zeroizing::new(b64(&keys.export()));
                write_private_atomic(&key_path, encoded.as_bytes())?;
                machine_key_path_str = Some(key_path.display().to_string());
            }

            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "policy": issued.grant.policy,
                    "subject": issued.grant.subject,
                    "vault": issued.grant.vault.as_str(),
                    "machineId": issued.machine_id.0,
                    "trustAnchor": issued.trust_anchor.to_string(),
                    "issuedAt": issued.grant.issued_at,
                    "expiresAt": issued.grant.expires_at,
                    "ttlSecs": issued.grant.ttl_secs,
                    "bundleFile": out_bundle.display().to_string(),
                    "machineKeyFile": machine_key_path_str,
                }))?;
            } else {
                println!(
                    "Issued scoped ephemeral bundle for subject {} (vault={}, ttl={}s, machine={}) -> {} (0600).",
                    sanitize_terminal(&issued.grant.subject),
                    sanitize_terminal(issued.grant.vault.as_str()),
                    issued.grant.ttl_secs,
                    sanitize_terminal(&issued.machine_id.0),
                    out_bundle.display(),
                );
                println!("Trust anchor: {}", issued.trust_anchor);
                if let Some(mk) = machine_key_path_str {
                    println!("Machine key:  {mk} (0600)");
                }
            }
            Ok(0)
        }
        WorkloadCommand::K8sManifest {
            namespace,
            external_secret_name,
            secret_store_name,
            target_secret_name,
            refresh_interval,
            vault,
            provider_url,
            service_account,
            oidc_audience,
            keys,
            store_only,
            out_file,
        } => {
            let vref = if vault.starts_with("at:space/") {
                VaultRef::parse(&vault)?
            } else {
                let (engine, _) = ctx.engine().await?;
                resolve_vault(&engine, &vault).await?
            };
            let key_mappings = parse_k8s_key_mappings(&keys)?;
            let cfg = K8sExternalSecretConfig {
                namespace,
                external_secret_name,
                secret_store_name,
                target_secret_name,
                refresh_interval,
                vault: vref,
                provider_url,
                service_account_name: service_account,
                oidc_audience,
                keys: key_mappings,
            };
            let yaml = if store_only {
                render_k8s_secret_store_yaml(&cfg)?
            } else {
                render_k8s_external_secret_yaml(&cfg)?
            };
            if let Some(path) = out_file {
                write_private_atomic(&path, yaml.as_bytes())?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "outFile": path.display().to_string(),
                        "namespace": cfg.namespace,
                        "vault": cfg.vault.as_str(),
                        "bytes": yaml.len(),
                    }))?;
                } else {
                    println!(
                        "Wrote Kubernetes External Secrets manifest to {} (0600).",
                        path.display()
                    );
                }
            } else if ctx.is_json() {
                print_json(&serde_json::json!({
                    "namespace": cfg.namespace,
                    "vault": cfg.vault.as_str(),
                    "manifest": yaml,
                }))?;
            } else if std::io::stdout().is_terminal() {
                print!("{}", sanitize_terminal_keep_newlines(&yaml));
            } else {
                print!("{yaml}");
            }
            Ok(0)
        }
        WorkloadCommand::SecretProvider {
            policy,
            jwks,
            vault,
            token_file,
            token,
            keys,
            ttl,
            out_file,
        } => {
            let pol = load_policy(&policy)?;
            let jwk_set = load_jwks(&jwks)?;
            let jwt = read_jwt_input(token_file.as_deref(), token.as_deref())?;
            let requested_ttl = ttl.as_deref().map(parse_duration).transpose()?;

            let (engine, _) = ctx.engine().await?;
            let vref = resolve_vault(&engine, &vault).await?;
            let now = SystemClock.now();
            let grant = pol.authorize_jwt(
                &jwt,
                &jwk_set,
                &vref,
                requested_ttl,
                DEFAULT_CLOCK_SKEW_SECS,
                now,
            )?;

            let (evaluated, _) = engine.evaluate_with_warnings(&vref).await?;
            let mut env = match evaluated.env {
                Some(env) => {
                    validate_env(&env)?;
                    env
                }
                None => engine.env(&vref).await?,
            };
            if !keys.is_empty() {
                env.retain(|k, _| keys.iter().any(|wanted| wanted == k));
            }

            let payload = render_secret_provider_response(&grant, &env)?;
            for v in env.values_mut() {
                v.zeroize();
            }

            if let Some(path) = out_file {
                write_private_atomic(&path, payload.as_bytes())?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "policy": grant.policy,
                        "subject": grant.subject,
                        "vault": grant.vault.as_str(),
                        "outFile": path.display().to_string(),
                        "bytes": payload.len(),
                    }))?;
                } else {
                    eprintln!(
                        "Wrote secret provider response ({} bytes) to {} (0600).",
                        payload.len(),
                        path.display(),
                    );
                }
            } else if std::io::stdout().is_terminal() {
                println!("{}", sanitize_terminal_keep_newlines(&payload));
            } else {
                println!("{}", payload.as_str());
            }
            Ok(0)
        }
    }
}

/// Parses `--key SECRET_KEY=REMOTE_KEY[:PROPERTY]` arguments.
pub fn parse_k8s_key_mappings(raw: &[String]) -> Result<Vec<K8sSecretKeyMapping>> {
    let mut out = Vec::with_capacity(raw.len());
    for entry in raw {
        let (secret_key, rhs) = entry.split_once('=').with_context(|| {
            format!(
                "--key {:?} must be `SECRET_KEY=REMOTE_KEY` or `SECRET_KEY=REMOTE_KEY:PROPERTY`",
                sanitize_terminal(entry)
            )
        })?;
        let (remote_key, property) = match rhs.split_once(':') {
            Some((r, p)) => (r.trim().to_owned(), Some(p.trim().to_owned())),
            None => (rhs.trim().to_owned(), None),
        };
        out.push(K8sSecretKeyMapping {
            secret_key: secret_key.trim().to_owned(),
            remote_key,
            property,
        });
    }
    Ok(out)
}

fn load_jwks(path: &Path) -> Result<JwkSet> {
    let raw = read_regular_text(path, MAX_POLICY_BYTES, "JWKS")?;
    Ok(JwkSet::from_json(&raw)?)
}

fn load_policy(path: &Path) -> Result<WorkloadPolicy> {
    let raw = read_regular_text(path, MAX_POLICY_BYTES, "workload policy")?;
    let policy: WorkloadPolicy =
        serde_json::from_str(&raw).context("parsing WorkloadPolicy JSON")?;
    policy.validate()?;
    Ok(policy)
}

fn read_jwt_input(token_file: Option<&Path>, raw_token: Option<&str>) -> Result<Zeroizing<String>> {
    if let Some(raw) = raw_token {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            bail!("--token cannot be empty");
        }
        return Ok(Zeroizing::new(trimmed.to_owned()));
    }
    if let Some(path) = token_file {
        if path == Path::new("-") {
            return read_stdin_bounded_text(MAX_JWT_BYTES, "OIDC JWT");
        }
        return read_regular_text(path, MAX_JWT_BYTES, "OIDC JWT");
    }
    if let Ok(env_tok) = std::env::var("DERN_OIDC_TOKEN") {
        let z = Zeroizing::new(env_tok.trim().to_owned());
        if z.is_empty() {
            bail!("DERN_OIDC_TOKEN cannot be empty");
        }
        return Ok(z);
    }
    read_stdin_bounded_text(MAX_JWT_BYTES, "OIDC JWT")
}

fn read_regular_text(path: &Path, max_bytes: usize, what: &str) -> Result<Zeroizing<String>> {
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("checking {}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!(
            "{what} path {} must be a regular non-symlink file",
            path.display()
        );
    }
    if meta.len() > u64::try_from(max_bytes).expect("fits u64") {
        bail!("{what} file {} exceeds {max_bytes} bytes", path.display());
    }
    let s = std::fs::read_to_string(path)
        .with_context(|| format!("reading {what} {}", path.display()))?;
    Ok(Zeroizing::new(s.trim().to_owned()))
}

fn read_stdin_bounded_text(max_bytes: usize, what: &str) -> Result<Zeroizing<String>> {
    let mut buf = Zeroizing::new(Vec::new());
    let limit = u64::try_from(max_bytes + 1).expect("fits u64");
    std::io::stdin().take(limit).read_to_end(&mut buf)?;
    if buf.len() > max_bytes {
        bail!("{what} from stdin exceeds {max_bytes} bytes");
    }
    let s = String::from_utf8(std::mem::take(&mut *buf))
        .with_context(|| format!("{what} must be valid UTF-8"))?;
    let trimmed = s.trim().to_owned();
    if trimmed.is_empty() {
        bail!("empty {what}");
    }
    Ok(Zeroizing::new(trimmed))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::encoding::unb64;
    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::item::ItemType;
    use dern_core::nsid;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::ports::{Clock as _, SystemClock};
    use dern_core::vault::VaultRef;
    use dern_core::workload::{
        Jwk, JwkSet, K8sExternalSecretConfig, OidcVerificationOptions, WorkloadPolicy,
        render_k8s_external_secret_yaml, render_secret_provider_response, verify_oidc_jwt,
    };

    use super::parse_k8s_key_mappings;

    #[tokio::test]
    async fn workload_jwt_verify_issue_bundle_k8s_manifest_and_secret_provider_work() {
        let now = SystemClock.now();
        let x: [u8; 32] = unb64("cVBkEEYovx73lUySU6o8_xeOLEw0aVCNHShVRzkOu0s")
            .unwrap()
            .try_into()
            .unwrap();
        let y: [u8; 32] = unb64("1HAgv-sq6UEICRqjsWWx9cvqRJHv2Z_jZKHGXMmbZ0A")
            .unwrap()
            .try_into()
            .unwrap();
        let jwks = JwkSet {
            keys: vec![Jwk::ec_p256(Some("test-k1".into()), &x, &y)],
        };
        let jwt = "eyJhbGciOiJFUzI1NiIsInR5cCI6IkpXVCIsImtpZCI6InRlc3QtazEifQ.eyJpc3MiOiJodHRwczovL3Rva2VuLmFjdGlvbnMuZ2l0aHVidXNlcmNvbnRlbnQuY29tIiwic3ViIjoicmVwbzpyYXdrb2RlL2Rlcm46cmVmOnJlZnMvaGVhZHMvbWFpbiIsImF1ZCI6ImRlcm4td29ya2xvYWRzIiwiaWF0IjoxNzAwMDAwMDAwLCJleHAiOjQxMDI0NDQ4MDB9.ccK-gxYK51dsOqQu9pgnbjp-sDq6Ab-_gsWDGLg3bXT62KOQ36we--KjGBlMA34KHMJq1qCKGMKfGxTZNVxkXQ";

        let net = MemoryNetwork::new();
        let (engine, _) = Engine::init_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();
        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "env".into(),
                    kind: ItemType::parse("#Env").unwrap(),
                    fields: BTreeMap::from([("DB_PASS".into(), "wk-secret-42".into())]),
                    notes: None,
                },
            )
            .await
            .unwrap();

        let opts = OidcVerificationOptions::new(
            "https://token.actions.githubusercontent.com",
            "dern-workloads",
            now,
        );
        // `alg=none` must always be rejected.
        let alg_none_jwt = "eyJhbGciOiJub25lIn0.eyJpc3MiOiJodHRwczovL3Rva2VuLmFjdGlvbnMuZ2l0aHVidXNlcmNvbnRlbnQuY29tIiwic3ViIjoicmVwbzpyYXdrb2RlL2Rlcm46cmVmOnJlZnMvaGVhZHMvbWFpbiIsImF1ZCI6ImRlcm4td29ya2xvYWRzIiwiZXhwIjo0MTAyNDQ0ODAwfQ.";
        assert!(verify_oidc_jwt(alg_none_jwt, &jwks, &opts).is_err());

        let claims = verify_oidc_jwt(jwt, &jwks, &opts).unwrap();
        assert_eq!(claims.sub, "repo:rawkode/dern:ref:refs/heads/main");

        let policy = WorkloadPolicy {
            name: "gh-ci".into(),
            issuer: "https://token.actions.githubusercontent.com".into(),
            subject_pattern: "repo:rawkode/*".into(),
            audience: "dern-workloads".into(),
            allowed_vaults: vec![personal.clone()],
            max_ttl_secs: 300,
            required_claims: BTreeMap::new(),
        };
        let issued = engine
            .issue_workload_bundle(&policy, jwt, &jwks, &personal, Some(120))
            .await
            .unwrap();
        assert_eq!(issued.grant.ttl_secs, 120);
        assert!(issued.machine_keys.is_some());

        let mappings = parse_k8s_key_mappings(&["DB_PASS=env:DB_PASS".into()]).unwrap();
        let manifest = render_k8s_external_secret_yaml(&K8sExternalSecretConfig {
            namespace: "prod".into(),
            external_secret_name: "app-secrets".into(),
            secret_store_name: "dern-store".into(),
            target_secret_name: "app-k8s-secret".into(),
            refresh_interval: "15m".into(),
            vault: personal.clone(),
            provider_url: "https://dern-provider.internal/v1/secrets".into(),
            service_account_name: "app-sa".into(),
            oidc_audience: Some("dern-workloads".into()),
            keys: mappings,
        })
        .unwrap();
        assert!(manifest.contains("kind: SecretStore"));
        assert!(manifest.contains("kind: ExternalSecret"));

        let resp = render_secret_provider_response(
            &issued.grant,
            &BTreeMap::from([("DB_PASS".into(), "wk-secret-42".into())]),
        )
        .unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&resp).unwrap();
        assert_eq!(parsed["data"]["DB_PASS"], "wk-secret-42");
    }
}
