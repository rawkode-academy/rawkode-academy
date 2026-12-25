//! Ed25519 signatures over the extension's exact message with a non-exportable key.
//! A binding is chosen by installation ID. A repository path, guest response or client
//! request can never select the Cloud KMS resource.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use crc_fast::{CrcAlgorithm, checksum};
use ed25519_dalek::VerifyingKey;
use ed25519_dalek::pkcs8::DecodePublicKey as _;
use reqwest::{Method, RequestBuilder};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::json;
use tartan_config::file_signing::{SigningConfig, SigningKey};
use tartan_forge::oidc_source::OidcTokenSource;
use tartan_telemetry::HttpCall;
use tokio::sync::OnceCell;

use super::{KeyOwner, PublicKey, Signature, Signer};
use crate::secrets::gcp::GcpEndpoints;
use crate::secrets::google::GoogleSession;

const API: &str = "https://cloudkms.googleapis.com/v1";
const MAX_DATA: usize = 64 * 1024;
const MAX_REPLY: usize = 16 * 1024;

/// Google Cloud KMS signer for the installations listed in the deployment.
pub struct KmsSigner {
    session: GoogleSession,
    keys: BTreeMap<String, BoundKey>,
    api: String,
}

struct BoundKey {
    name: String,
    version: String,
    // A version is immutable. A transient error leaves the cell empty so a later call can retry.
    public: OnceCell<VerifyingKey>,
}

impl From<&SigningKey> for BoundKey {
    fn from(binding: &SigningKey) -> Self {
        Self {
            name: binding.name().to_owned(),
            version: binding.version().to_owned(),
            public: OnceCell::new(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PublicReply {
    name: String,
    algorithm: String,
    pem: String,
    pem_crc32c: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignReply {
    name: String,
    verified_data_crc32c: bool,
    signature: String,
    signature_crc32c: String,
}

fn crc32c(bytes: &[u8]) -> String {
    checksum(CrcAlgorithm::Crc32Iscsi, bytes).to_string()
}

impl KmsSigner {
    /// Construct the signer without contacting Google. Keys are provisioned independently
    /// of the gateway, which only needs permission to view public keys and sign messages.
    pub fn new(config: &SigningConfig, identity: Arc<dyn OidcTokenSource>) -> Result<Self> {
        let endpoints = GcpEndpoints::default();
        let session = GoogleSession::new(
            config.google.clone(),
            identity,
            endpoints.sts,
            endpoints.iam_credentials,
        )?;
        Ok(Self {
            session,
            keys: config
                .installations
                .iter()
                .map(|(id, binding)| (id.clone(), BoundKey::from(binding)))
                .collect(),
            api: API.to_owned(),
        })
    }

    fn bound_key(&self, owner: KeyOwner<'_>) -> Result<&BoundKey> {
        self.keys
            .get(owner.installation_id)
            .context("no file signing key configured for this installation")
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: &Method,
        request: RequestBuilder,
    ) -> Result<T> {
        let token = self.session.access_token().await?;
        let mut response = HttpCall::new("google-cloud-kms", method)
            .send(request.bearer_auth(token).send(), |r| r.status().as_u16())
            .await
            .context("contact Cloud KMS")?;
        if !response.status().is_success() {
            // Do not include service response bodies in gateway errors.
            bail!("Cloud KMS returned {}", response.status());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            ensure!(
                chunk.len() <= MAX_REPLY - bytes.len(),
                "Cloud KMS reply is too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).context("decode Cloud KMS response")
    }

    async fn public<'a>(&self, key: &'a BoundKey) -> Result<&'a VerifyingKey> {
        key.public
            .get_or_try_init(|| async {
                let url = format!("{}/{}/publicKey", self.api, key.version);
                let reply: PublicReply = self
                    .request(&Method::GET, self.session.http.get(url))
                    .await?;
                ensure!(
                    reply.name == key.version,
                    "unexpected Cloud KMS key version"
                );
                ensure!(
                    reply.algorithm == "EC_SIGN_ED25519",
                    "Cloud KMS key must use EC_SIGN_ED25519"
                );
                ensure!(
                    reply.pem_crc32c == crc32c(reply.pem.as_bytes()),
                    "Cloud KMS public key checksum mismatch"
                );
                VerifyingKey::from_public_key_pem(&reply.pem)
                    .context("decode Cloud KMS Ed25519 key")
            })
            .await
    }
}

#[async_trait]
impl Signer for KmsSigner {
    async fn public_key(&self, owner: KeyOwner<'_>) -> Result<PublicKey> {
        let key = self.bound_key(owner)?;
        Ok(PublicKey {
            name: key.name.clone(),
            key: STANDARD.encode(self.public(key).await?.as_bytes()),
        })
    }

    async fn sign(&self, owner: KeyOwner<'_>, message: &[u8]) -> Result<Signature> {
        ensure!(message.len() <= MAX_DATA, "Cloud KMS data exceeds 64 KiB");
        let key = self.bound_key(owner)?;
        let public = self.public(key).await?;
        let url = format!("{}/{}:asymmetricSign", self.api, key.version);
        let request = self.session.http.post(url).json(&json!({
            "data": STANDARD.encode(message),
            "dataCrc32c": crc32c(message),
        }));
        let reply: SignReply = self.request(&Method::POST, request).await?;
        ensure!(
            reply.name == key.version,
            "unexpected Cloud KMS signing key version"
        );
        ensure!(
            reply.verified_data_crc32c,
            "Cloud KMS did not verify the data checksum"
        );
        let bytes = STANDARD
            .decode(&reply.signature)
            .context("decode Cloud KMS signature")?;
        ensure!(
            reply.signature_crc32c == crc32c(&bytes),
            "Cloud KMS signature checksum mismatch"
        );
        let signature = ed25519_dalek::Signature::from_slice(&bytes)
            .context("read Cloud KMS Ed25519 signature")?;
        public
            .verify_strict(message, &signature)
            .context("verify Cloud KMS signature")?;
        Ok(Signature {
            key_name: key.name.clone(),
            signature: reply.signature,
        })
    }
}

#[cfg(test)]
mod tests;
