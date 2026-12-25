//! Secrets the forge makes and keeps itself, such as deploy keys, behind
//! [`SecretStore`] so a deployment can keep them in a key management service instead.
//!
//! The forge's own store, [`ObjectSecrets`], keeps each secret as an object under `secrets/` in
//! the forge's object store. With `TARTAN_SECRETS_KEY` (32 bytes, base64) set, every secret is
//! sealed with XChaCha20-Poly1305 under that key and its name, so a copy of the bucket alone
//! does not reveal them; unsealed objects are refused unless `TARTAN_SECRETS_MIGRATE_UNSEALED=1`
//! opts in to re-sealing legacy unsealed objects in place on read. Without `TARTAN_SECRETS_KEY`
//! they are stored as they are, and the forge says so when it starts.
//!
//! The cloud stores, [`aws::AwsSecretsManager`], [`gcp::GcpSecretManager`] and
//! [`infisical::Infisical`], keep them in AWS Secrets Manager, Google Cloud Secret Manager or
//! Infisical. They sign in with OIDC workload identity. [`cloud_store`] selects a provider
//! from the `secrets` block in the deployment's `forge.cue`.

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
pub(crate) mod google;
pub mod infisical;
mod names;
pub mod sigv4;

/// Where the forge keeps the secrets it makes.
///
/// Names are `/`-separated parts of `A-Z a-z 0-9 _ -`, such as `extensions/<installation id>/deploy-keys`.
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
/// The variable opting [`ObjectSecrets`] in to re-sealing legacy unsealed secrets on read.
pub const MIGRATE_UNSEALED_VARIABLE: &str = "TARTAN_SECRETS_MIGRATE_UNSEALED";

const SEALED: &[u8] = b"tartan-sealed-v1:";
const NONCE: usize = 24;

/// Result of opening a stored object before optional migration persistence.
enum Opened {
    Plaintext(Zeroizing<Vec<u8>>),
    NeedsMigration(Zeroizing<Vec<u8>>),
}

/// Secrets as objects under `secrets/` in the forge's object store.
pub struct ObjectSecrets {
    store: Arc<dyn ObjectStore>,
    cipher: Option<Sealer>,
    migrate_unsealed: bool,
}

impl ObjectSecrets {
    /// Secrets in `store`, sealed under `key` (base64 of 32 bytes) when one is given.
    pub fn new(store: Arc<dyn ObjectStore>, key: Option<&str>) -> Result<Self> {
        let cipher = key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(|key| Sealer::new(key, KEY_VARIABLE))
            .transpose()?;
        Ok(Self {
            store,
            cipher,
            migrate_unsealed: false,
        })
    }

    /// Enables reading legacy unsealed objects when a sealing key is configured, re-sealing and
    /// persisting them in place on read.
    ///
    /// Sealed objects that fail AEAD authentication or are truncated are still rejected hard even
    /// when migration is enabled.
    #[must_use]
    pub fn with_migrate_unsealed(mut self, migrate_unsealed: bool) -> Self {
        self.migrate_unsealed = migrate_unsealed;
        self
    }

    /// Whether secrets are sealed.
    pub fn sealed(&self) -> bool {
        self.cipher.is_some()
    }

    /// Whether legacy unsealed secrets will be migrated in place on read.
    pub fn migrates_unsealed(&self) -> bool {
        self.cipher.is_some() && self.migrate_unsealed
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
        cipher.seal(name, value)
    }

    fn open(&self, name: &str, stored: &[u8]) -> Result<Opened> {
        match (stored.strip_prefix(SEALED), &self.cipher) {
            (None, None) => Ok(Opened::Plaintext(Zeroizing::new(stored.to_vec()))),
            (None, Some(_)) if self.migrate_unsealed => {
                Ok(Opened::NeedsMigration(Zeroizing::new(stored.to_vec())))
            }
            (None, Some(_)) => bail!(
                "{name} is unsealed, but {KEY_VARIABLE} is configured; refusing plaintext secret"
            ),
            (Some(_), None) => bail!("{name} is sealed, and {KEY_VARIABLE} is not set"),
            (Some(_), Some(cipher)) => cipher.open(name, stored).map(Opened::Plaintext),
        }
    }
}

/// Authenticated encryption shared by object secrets and durable MCP subscriptions.
/// Bind each ciphertext to its purpose and identity, so two rows cannot be swapped.
pub(crate) struct Sealer(XChaCha20Poly1305);

impl Sealer {
    pub(crate) fn new(key: &str, variable: &str) -> Result<Self> {
        let bytes = Zeroizing::new(
            base64::engine::general_purpose::STANDARD
                .decode(key.trim())
                .with_context(|| format!("{variable} is not base64"))?,
        );
        let cipher = XChaCha20Poly1305::new_from_slice(&bytes).map_err(|_| {
            anyhow::anyhow!("{variable} must be 32 bytes, base64; it is {}", bytes.len())
        })?;
        Ok(Self(cipher))
    }

    pub(crate) fn seal(&self, name: &str, value: &[u8]) -> Result<Vec<u8>> {
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
        let sealed = self
            .0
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

    pub(crate) fn open(&self, name: &str, stored: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        let (nonce, sealed) = stored
            .strip_prefix(SEALED)
            .and_then(|bytes| bytes.split_at_checked(NONCE))
            .with_context(|| format!("{name} is damaged"))?;
        self.0
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: sealed,
                    aad: name.as_bytes(),
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| anyhow::anyhow!("{name} does not open with the configured key"))
    }
}

impl fmt::Debug for ObjectSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectSecrets")
            .field("sealed", &self.sealed())
            .field("migrate_unsealed", &self.migrates_unsealed())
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
            Ok(found) => {
                let bytes = found.bytes().await?;
                match self.open(name, &bytes)? {
                    Opened::Plaintext(value) => Ok(Some(value)),
                    Opened::NeedsMigration(value) => {
                        let sealed = self.seal(name, &value)?;
                        self.store
                            .put(&path, PutPayload::from(sealed))
                            .await
                            .with_context(|| {
                                format!("re-sealing unsealed secret {name} at {path}")
                            })?;
                        tracing::warn!(
                            secret = name,
                            path = %path,
                            "migrated unsealed secret to sealed storage"
                        );
                        Ok(Some(value))
                    }
                }
            }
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

    #[tokio::test]
    async fn migration_mode_reseals_unsealed_secret_for_strict_reads() {
        let objects: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let plaintext = b"-----BEGIN OPENSSH PRIVATE KEY-----\nlegacy-key\n";
        objects
            .put(
                &Path::from("secrets/mirrors/r/legacy"),
                PutPayload::from_static(plaintext),
            )
            .await
            .expect("put plaintext");

        let strict = ObjectSecrets::new(objects.clone(), Some(KEY)).expect("strict");
        assert!(!strict.migrates_unsealed());
        assert!(strict.get("mirrors/r/legacy").await.is_err());

        let migrating = ObjectSecrets::new(objects.clone(), Some(KEY))
            .expect("migrating")
            .with_migrate_unsealed(true);
        assert!(migrating.migrates_unsealed());
        let read = migrating
            .get("mirrors/r/legacy")
            .await
            .expect("migrate read")
            .expect("present");
        assert_eq!(read.as_slice(), plaintext);

        let raw = objects
            .get(&Path::from("secrets/mirrors/r/legacy"))
            .await
            .expect("stored")
            .bytes()
            .await
            .expect("bytes");
        assert!(raw.starts_with(SEALED), "object must now be sealed");
        assert!(
            !raw.windows(b"legacy-key".len())
                .any(|window| window == b"legacy-key"),
            "plaintext must not remain in object store"
        );

        // Subsequent strict-mode readers open the migrated secret without migration enabled.
        let strict_after = ObjectSecrets::new(objects, Some(KEY)).expect("strict after");
        let reopened = strict_after
            .get("mirrors/r/legacy")
            .await
            .expect("strict read after migration")
            .expect("present");
        assert_eq!(reopened.as_slice(), plaintext);
    }

    #[tokio::test]
    async fn migration_mode_still_rejects_tampered_or_corrupt_sealed_ciphertext() {
        const OTHER_KEY: &str = "Hh0cGxoZGBcWFRQTEhEQDw4NDAsKCQgHBgUEAwIBAAA=";
        let objects: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let sealed = ObjectSecrets::new(objects.clone(), Some(KEY)).expect("key");
        sealed
            .put("mirrors/r/github", b"secret-key-bytes")
            .await
            .expect("put");

        let original = objects
            .get(&Path::from("secrets/mirrors/r/github"))
            .await
            .expect("get")
            .bytes()
            .await
            .expect("bytes")
            .to_vec();

        let migrating = ObjectSecrets::new(objects.clone(), Some(KEY))
            .expect("migrating")
            .with_migrate_unsealed(true);

        // 1. Bit-flipped ciphertext must fail AEAD authentication even in migration mode.
        let mut tampered = original.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        objects
            .put(
                &Path::from("secrets/mirrors/r/tampered"),
                PutPayload::from(tampered.clone()),
            )
            .await
            .expect("put tampered");
        let err = migrating
            .get("mirrors/r/tampered")
            .await
            .expect_err("tampered sealed ciphertext must fail");
        assert!(err.to_string().contains("does not open"), "{err}");
        let still_tampered = objects
            .get(&Path::from("secrets/mirrors/r/tampered"))
            .await
            .expect("still there")
            .bytes()
            .await
            .expect("bytes");
        assert_eq!(still_tampered.as_ref(), tampered.as_slice());

        // 2. Truncated sealed header/nonce must fail hard.
        objects
            .put(
                &Path::from("secrets/mirrors/r/truncated"),
                PutPayload::from([SEALED, b"short"].concat()),
            )
            .await
            .expect("put truncated");
        let err = migrating
            .get("mirrors/r/truncated")
            .await
            .expect_err("truncated sealed blob must fail");
        assert!(err.to_string().contains("damaged"), "{err}");

        // 3. Valid sealed blob copied under another name (AAD mismatch) must fail hard.
        objects
            .put(
                &Path::from("secrets/mirrors/r/copied"),
                PutPayload::from(original.clone()),
            )
            .await
            .expect("put copied");
        assert!(migrating.get("mirrors/r/copied").await.is_err());

        // 4. Valid sealed blob opened with a different key must fail hard even in migration mode.
        let wrong_key = ObjectSecrets::new(objects, Some(OTHER_KEY))
            .expect("other key")
            .with_migrate_unsealed(true);
        assert!(wrong_key.get("mirrors/r/github").await.is_err());
    }
}
