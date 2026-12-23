//! Signs the documents extensions store.
//!
//! Every installation has a key of its own. [`Signer`] says which one and signs with it, so the
//! key can live in a key service that never hands it out.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use object_store::path::Path;
use object_store::{ObjectStore, ObjectStoreExt, PutMode, PutPayload};
use serde::{Deserialize, Serialize};
use ssh_key::private::Ed25519Keypair;
use zeroize::Zeroizing;

use crate::secrets::SecretStore;

/// Whose key to use.
#[derive(Clone, Copy, Debug)]
pub struct KeyOwner<'a> {
    /// The installation.
    pub installation_id: &'a str,
    /// The name a new key gets. A key keeps the name it was made with, since clients trust it by
    /// that name even after the repository moved.
    pub name: &'a str,
}

/// An Ed25519 public key and the name signatures carry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicKey {
    /// The name.
    pub name: String,
    /// The key's 32 bytes, in base64.
    pub key: String,
}

/// A signature and the name of the key that made it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// The key's name.
    pub key_name: String,
    /// The signature's 64 bytes, in base64.
    pub signature: String,
}

/// Signs with installations' keys.
#[async_trait]
pub trait Signer: Send + Sync {
    /// The owner's public key, making the key first if there is none.
    async fn public_key(&self, owner: KeyOwner<'_>) -> Result<PublicKey>;

    /// Signs `message` with the owner's key, making the key first if there is none.
    async fn sign(&self, owner: KeyOwner<'_>, message: &[u8]) -> Result<Signature>;
}

/// Keys the forge keeps itself, among its secrets. For development: a deployed forge holds no
/// signing keys.
pub struct LocalSigner {
    store: Arc<dyn ObjectStore>,
    secrets: Arc<dyn SecretStore>,
    known: Mutex<HashMap<String, Arc<Known>>>,
}

struct Known {
    public: PublicKey,
    keypair: Ed25519Keypair,
}

/// What `signing/<installation>.json` says of an installation's key.
#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    public: PublicKey,
    /// The secret that holds the private half.
    secret: String,
}

impl LocalSigner {
    /// A signer that keeps its keys in `secrets` and says whose they are in `store`.
    pub fn new(store: Arc<dyn ObjectStore>, secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            store,
            secrets,
            known: Mutex::default(),
        }
    }

    async fn key(&self, owner: KeyOwner<'_>) -> Result<Arc<Known>> {
        let id = owner.installation_id;
        let known = |keys: &Mutex<HashMap<String, Arc<Known>>>| {
            let keys = keys.lock().unwrap_or_else(PoisonError::into_inner);
            keys.get(id).cloned()
        };
        if let Some(key) = known(&self.known) {
            return Ok(key);
        }
        let key = match self.recorded(id).await? {
            Some(key) => key,
            None => self.make(owner).await?,
        };
        let key = Arc::new(key);
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned(), key.clone());
        Ok(key)
    }

    fn record_path(installation_id: &str) -> Path {
        Path::from(format!("signing/{installation_id}.json"))
    }

    async fn recorded(&self, installation_id: &str) -> Result<Option<Known>> {
        let path = Self::record_path(installation_id);
        let bytes = match self.store.get(&path).await {
            Ok(found) => found.bytes().await?,
            Err(object_store::Error::NotFound { .. }) => return Ok(None),
            Err(error) => return Err(error).context("read a signing key's record"),
        };
        let record: Record = serde_json::from_slice(&bytes).context("a signing key's record")?;
        let seed = self
            .secrets
            .get(&record.secret)
            .await?
            .ok_or_else(|| anyhow!("signing key {} is gone", record.public.name))?;
        let seed: Zeroizing<[u8; 32]> = Zeroizing::new(
            seed.as_slice()
                .try_into()
                .context("a signing key is 32 bytes")?,
        );
        Ok(Some(Known {
            public: record.public,
            keypair: Ed25519Keypair::from_seed(&seed),
        }))
    }

    async fn make(&self, owner: KeyOwner<'_>) -> Result<Known> {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut()).map_err(|error| anyhow!("randomness: {error}"))?;
        let mut suffix = [0u8; 8];
        getrandom::fill(&mut suffix).map_err(|error| anyhow!("randomness: {error}"))?;
        let keypair = Ed25519Keypair::from_seed(&seed);
        let record = Record {
            public: PublicKey {
                name: owner.name.to_owned(),
                key: STANDARD.encode(keypair.public.as_ref()),
            },
            // Its own name, so that two gateways making the key at once don't mix the halves.
            secret: format!("signing/{}/{}", owner.installation_id, hex::encode(suffix)),
        };
        self.secrets.put(&record.secret, seed.as_ref()).await?;
        let stored = self
            .store
            .put_opts(
                &Self::record_path(owner.installation_id),
                PutPayload::from(serde_json::to_vec(&record)?),
                PutMode::Create.into(),
            )
            .await;
        match stored {
            Ok(_) => Ok(Known {
                public: record.public,
                keypair,
            }),
            Err(object_store::Error::AlreadyExists { .. }) => {
                if let Err(error) = self.secrets.delete(&record.secret).await {
                    tracing::warn!(error = %format!("{error:#}"), "could not delete an unused signing key");
                }
                match self.recorded(owner.installation_id).await? {
                    Some(key) => Ok(key),
                    None => bail!("the signing key's record disappeared"),
                }
            }
            Err(error) => Err(error).context("record a signing key"),
        }
    }
}

#[async_trait]
impl Signer for LocalSigner {
    async fn public_key(&self, owner: KeyOwner<'_>) -> Result<PublicKey> {
        Ok(self.key(owner).await?.public.clone())
    }

    async fn sign(&self, owner: KeyOwner<'_>, message: &[u8]) -> Result<Signature> {
        use p256::ecdsa::signature::Signer as _;
        use ssh_key::Signature as SshSignature;
        let key = self.key(owner).await?;
        let signature: SshSignature = key
            .keypair
            .try_sign(message)
            .map_err(|error| anyhow!("sign: {error}"))?;
        Ok(Signature {
            key_name: key.public.name.clone(),
            signature: STANDARD.encode(signature.as_bytes()),
        })
    }
}

#[cfg(test)]
mod tests {
    use object_store::memory::InMemory;
    use p256::ecdsa::signature::Verifier as _;
    use ssh_key::public::Ed25519PublicKey;

    use super::*;
    use crate::secrets::ObjectSecrets;

    fn signer(store: &Arc<dyn ObjectStore>) -> LocalSigner {
        let secrets = ObjectSecrets::new(store.clone(), None).expect("secrets");
        LocalSigner::new(store.clone(), Arc::new(secrets))
    }

    #[tokio::test]
    async fn an_installation_keeps_its_key() {
        let store: Arc<dyn ObjectStore> = Arc::new(InMemory::new());
        let owner = |name| KeyOwner {
            installation_id: "ins_1",
            name,
        };
        let (one, two) = (signer(&store), signer(&store));
        // Two gateways that make it at once agree on one.
        let (first, second) = tokio::join!(
            one.public_key(owner("old-1")),
            two.public_key(owner("old-1"))
        );
        let public = first.expect("key");
        assert_eq!(public, second.expect("key"));
        // A moved repository keeps the name clients trust.
        assert_eq!(
            signer(&store)
                .public_key(owner("new-1"))
                .await
                .expect("key"),
            public
        );
        let signed = two.sign(owner("new-1"), b"message").await.expect("signed");
        assert_eq!(signed.key_name, "old-1");
        let key: [u8; 32] = STANDARD
            .decode(&public.key)
            .expect("base64")
            .try_into()
            .expect("32 bytes");
        let signature = ssh_key::Signature::new(
            ssh_key::Algorithm::Ed25519,
            STANDARD.decode(&signed.signature).expect("base64"),
        )
        .expect("signature");
        let key = ssh_key::public::KeyData::Ed25519(Ed25519PublicKey(key));
        key.verify(b"message", &signature).expect("verifies");
        assert!(key.verify(b"other", &signature).is_err());
        let other = KeyOwner {
            installation_id: "ins_2",
            name: "old-1",
        };
        assert_ne!(one.public_key(other).await.expect("key").key, public.key);
    }
}
