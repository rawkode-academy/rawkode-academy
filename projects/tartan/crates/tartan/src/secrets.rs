//! Secrets the forge makes and keeps itself, such as push mirrors' SSH keys, behind
//! [`SecretStore`] so a deployment can keep them in a key management service instead.
//!
//! The forge's own store, [`ObjectSecrets`], keeps each secret as an object under `secrets/` in
//! the forge's object store. With `TARTAN_SECRETS_KEY` (32 bytes, base64) set, every secret is
//! sealed with XChaCha20-Poly1305 under that key and its name, so a copy of the bucket alone
//! does not reveal them; without it they are stored as they are, and the forge says so when it
//! starts.
//!
//! The cloud stores, [`aws::AwsSecretsManager`], [`gcp::GcpSecretManager`] and
//! [`infisical::Infisical`], keep them in AWS Secrets Manager, Google Cloud Secret Manager or
//! Infisical, signing in with OIDC workload identity rather than a stored credential. The
//! deployment's `forge.cue` chooses one with its `secrets` block ([`from_config`]).

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use tartan_config::secret_backends::CloudSecretBackend;
use tartan_forge::Clock;
use tartan_forge::oidc_source::token_source_from_config;
use zeroize::Zeroizing;

pub mod aws;
mod cache;
#[cfg(test)]
mod cloud_tests;
pub mod gcp;
pub mod infisical;
mod names;
pub mod sigv4;

/// Where the forge keeps the secrets it makes.
///
/// Names are `/`-separated parts of `A-Z a-z 0-9 _ -`, such as `mirrors/<repo id>/<mirror>`.
#[async_trait]
pub trait SecretStore: Send + Sync + fmt::Debug {
    /// What kind of store this is, for logs: `local`, `aws` and so on.
    fn kind(&self) -> &'static str;

    /// Keeps `value` as `name`, replacing what was there.
    async fn put(&self, name: &str, value: &[u8]) -> Result<()>;

    /// The secret `name`, if the store has it.
    async fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>>;

    /// Forgets `name`; forgetting a secret the store does not have succeeds.
    async fn delete(&self, name: &str) -> Result<()>;
}

/// Whether `name` is a secret name every [`SecretStore`] accepts.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.split('/').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

/// Refuses a name that is not [`valid_name`].
fn check_name(name: &str) -> Result<()> {
    if !valid_name(name) {
        bail!("{name:?} is not a secret name");
    }
    Ok(())
}

/// The HTTP client the cloud stores call their APIs with.
fn http_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// Builds the cloud secret store `config` configures, signing in through its workload identity
/// token source.
pub fn cloud_store(
    config: &CloudSecretBackend,
    env_lookup: &dyn Fn(&str) -> Option<String>,
    clock: Arc<dyn Clock>,
) -> Result<Arc<dyn SecretStore>> {
    let identity = token_source_from_config(config.identity(), env_lookup, clock.clone())?;
    Ok(match config {
        CloudSecretBackend::Aws(aws) => Arc::new(aws::AwsSecretsManager::new(
            aws::AwsSecretsManagerOptions {
                region: aws.region.clone(),
                role_arn: aws.role_arn.clone(),
                prefix: aws.prefix.clone(),
                audience: aws.audience.clone(),
                endpoint: aws.endpoint.clone(),
                sts_endpoint: aws.sts_endpoint.clone(),
            },
            identity,
            clock,
        )?),
        CloudSecretBackend::Gcp(gcp) => Arc::new(gcp::GcpSecretManager::new(
            gcp::GcpSecretManagerOptions {
                project: gcp.project.clone(),
                workload_identity_provider: gcp.workload_identity_provider.clone(),
                service_account: gcp.service_account.clone(),
                prefix: gcp.prefix.clone(),
                audience: gcp.audience.clone(),
                endpoints: gcp::GcpEndpoints::default(),
            },
            identity,
        )?),
        CloudSecretBackend::Infisical(infisical) => Arc::new(infisical::Infisical::new(
            infisical::InfisicalOptions {
                url: infisical.url.clone(),
                identity_id: infisical.identity_id.clone(),
                organization: infisical.organization.clone(),
                project_id: infisical.project_id.clone(),
                environment: infisical.environment.clone(),
                path: infisical.path.clone(),
                prefix: infisical.prefix.clone(),
                audience: infisical.audience.clone(),
            },
            identity,
        )?),
    })
}

/// The variable holding the key [`ObjectSecrets`] seals secrets with.
pub const KEY_VARIABLE: &str = "TARTAN_SECRETS_KEY";

const SEALED: &[u8] = b"tartan-sealed-v1:";
const NONCE: usize = 24;

/// Secrets as objects under `secrets/` in the forge's object store.
pub struct ObjectSecrets {
    store: Arc<dyn ObjectStore>,
    cipher: Option<XChaCha20Poly1305>,
}

impl ObjectSecrets {
    /// Secrets in `store`, sealed under `key` (base64 of 32 bytes) when one is given.
    pub fn new(store: Arc<dyn ObjectStore>, key: Option<&str>) -> Result<Self> {
        let cipher = match key.map(str::trim).filter(|k| !k.is_empty()) {
            None => None,
            Some(key) => {
                let bytes = Zeroizing::new(
                    base64::engine::general_purpose::STANDARD
                        .decode(key)
                        .with_context(|| format!("{KEY_VARIABLE} is not base64"))?,
                );
                if bytes.len() != 32 {
                    bail!(
                        "{KEY_VARIABLE} must be 32 bytes, base64; it is {}",
                        bytes.len()
                    );
                }
                Some(XChaCha20Poly1305::new_from_slice(&bytes).expect("32 bytes"))
            }
        };
        Ok(Self { store, cipher })
    }

    /// Whether secrets are sealed.
    pub fn sealed(&self) -> bool {
        self.cipher.is_some()
    }

    fn path(name: &str) -> Result<Path> {
        if !valid_name(name) {
            bail!("{name:?} is not a secret name");
        }
        Ok(Path::from(format!("secrets/{name}")))
    }

    fn seal(&self, name: &str, value: &[u8]) -> Result<Vec<u8>> {
        let Some(cipher) = &self.cipher else {
            return Ok(value.to_vec());
        };
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
        let sealed = cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: value,
                    aad: name.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("could not seal {name}"))?;
        Ok([SEALED, &nonce, &sealed].concat())
    }

    fn open(&self, name: &str, stored: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        match (stored.strip_prefix(SEALED), &self.cipher) {
            (None, None) => Ok(Zeroizing::new(stored.to_vec())),
            (None, Some(_)) => bail!(
                "{name} is unsealed, but {KEY_VARIABLE} is configured; refusing plaintext secret"
            ),
            (Some(_), None) => bail!("{name} is sealed, and {KEY_VARIABLE} is not set"),
            (Some(rest), Some(cipher)) => {
                if rest.len() < NONCE {
                    bail!("{name} is damaged");
                }
                let (nonce, sealed) = rest.split_at(NONCE);
                cipher
                    .decrypt(
                        XNonce::from_slice(nonce),
                        Payload {
                            msg: sealed,
                            aad: name.as_bytes(),
                        },
                    )
                    .map(Zeroizing::new)
                    .map_err(|_| anyhow::anyhow!("{name} does not open with {KEY_VARIABLE}"))
            }
        }
    }
}

impl fmt::Debug for ObjectSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectSecrets")
            .field("sealed", &self.sealed())
            .finish_non_exhaustive()
    }
}

#[async_trait]
impl SecretStore for ObjectSecrets {
    fn kind(&self) -> &'static str {
        "local"
    }

    async fn put(&self, name: &str, value: &[u8]) -> Result<()> {
        let path = Self::path(name)?;
        let sealed = self.seal(name, value)?;
        self.store.put(&path, PutPayload::from(sealed)).await?;
        Ok(())
    }

    async fn get(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>> {
        let path = Self::path(name)?;
        match self.store.get(&path).await {
            Ok(found) => Ok(Some(self.open(name, &found.bytes().await?)?)),
            Err(object_store::Error::NotFound { .. }) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn delete(&self, name: &str) -> Result<()> {
        match self.store.delete(&Self::path(name)?).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use object_store::memory::InMemory;

    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    #[tokio::test]
    async fn seals_what_it_keeps() {
        let objects: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let secrets = ObjectSecrets::new(objects.clone(), Some(KEY)).expect("key");
        assert!(
            secrets
                .get("mirrors/r/github")
                .await
                .expect("get")
                .is_none()
        );
        secrets.put("mirrors/r/github", b"one").await.expect("kept");
        assert_eq!(
            secrets
                .get("mirrors/r/github")
                .await
                .expect("get")
                .as_deref()
                .map(Vec::as_slice),
            Some(&b"one"[..])
        );
        let raw = objects
            .get(&Path::from("secrets/mirrors/r/github"))
            .await
            .expect("stored")
            .bytes()
            .await
            .expect("bytes");
        assert!(raw.starts_with(SEALED) && !raw.ends_with(b"one"));
        // Another name cannot pass off this sealed value as its own.
        objects
            .put(
                &Path::from("secrets/mirrors/r/other"),
                PutPayload::from(raw.to_vec()),
            )
            .await
            .expect("copied");
        assert!(secrets.get("mirrors/r/other").await.is_err());
        // Without the key, sealed secrets do not open.
        let keyless = ObjectSecrets::new(objects, None).expect("no key");
        assert!(keyless.get("mirrors/r/github").await.is_err());
        secrets.delete("mirrors/r/github").await.expect("deleted");
        secrets
            .delete("mirrors/r/github")
            .await
            .expect("deleted twice");
        assert!(
            secrets
                .get("mirrors/r/github")
                .await
                .expect("get")
                .is_none()
        );
    }

    #[test]
    fn refuses_bad_keys_and_names() {
        let objects: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        assert!(ObjectSecrets::new(objects.clone(), Some("c2hvcnQ=")).is_err());
        assert!(ObjectSecrets::new(objects, Some("not base64!")).is_err());
        for name in ["", "../x", "a//b", "a/./b", "a b", "a.b"] {
            assert!(ObjectSecrets::path(name).is_err(), "{name:?}");
        }
    }

    #[tokio::test]
    async fn refuses_plaintext_downgrade_when_sealing_is_configured() {
        let objects: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        objects
            .put(
                &Path::from("secrets/mirrors/r/injected"),
                PutPayload::from_static(b"-----BEGIN OPENSSH PRIVATE KEY-----"),
            )
            .await
            .expect("put plaintext");
        let sealed = ObjectSecrets::new(objects.clone(), Some(KEY)).expect("key");
        let err = sealed
            .get("mirrors/r/injected")
            .await
            .expect_err("must reject plaintext secret when key is configured");
        assert!(err.to_string().contains("unsealed"), "{err}");

        // Without a key (development mode), unsealed blobs still open.
        let unsealed = ObjectSecrets::new(objects, None).expect("no key");
        assert!(
            unsealed
                .get("mirrors/r/injected")
                .await
                .expect("unsealed get")
                .is_some()
        );
    }
}
