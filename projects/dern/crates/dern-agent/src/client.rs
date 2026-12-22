//! Client for connecting to a running [`crate::AgentServer`] over
//! OS-authenticated local IPC.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as BASE64_STD, URL_SAFE_NO_PAD as BASE64_URL};
use zeroize::Zeroizing;

use crate::error::{AgentError, Result};
use crate::ipc::{IpcStream, PeerIdentity, connect_ipc, default_socket_path, socket_path_for_home};
use crate::protocol::{
    ActionApproval, ActionKind, AgentRequest, AgentResponse, AgentStatus, EnvResult, ForwardedPeer,
    ItemDetail, ItemSearchResult, NmhWireMessage, PairingCodeAction, PasskeyAssertionPayload,
    PasskeyAssertionResult, PasskeyCreatePayload, PasskeyCreatedResult, PendingPairing,
    ProfileInfo, PutItemPayload, SshSignPayload, SshSignResult, TotpResult, UnlockMethod,
    VaultSummary,
};
use crate::ssh::{
    RSA_DEFERRED_MSG, SshIdentity, SshKeyAlgorithm, SshSigHashAlgorithm, build_sshsig_signed_data,
    create_ssh_sig_armor, resolve_unique_identity,
};

/// IPC client talking to [`crate::AgentServer`].
pub struct AgentClient {
    stream: IpcStream,
}

impl AgentClient {
    /// Connects to an agent IPC socket / named pipe at `path` and verifies
    /// OS peer authentication.
    pub async fn connect(path: impl AsRef<Path>) -> Result<Self> {
        let stream = connect_ipc(path).await?;
        Ok(Self { stream })
    }

    /// Connects to the agent socket associated with Dern's `home` directory.
    pub async fn connect_for_home(home: &Path) -> Result<Self> {
        Self::connect(socket_path_for_home(home)).await
    }

    /// Connects to the agent for the default Dern home (`DERN_HOME`, else
    /// `~/.dern`), or to `DERN_AGENT_SOCK`.
    pub async fn connect_default() -> Result<Self> {
        let path = default_socket_path()?;
        Self::connect(path).await
    }

    /// Returns the authenticated OS peer identity of the daemon process.
    #[must_use]
    pub fn peer(&self) -> &PeerIdentity {
        self.stream.peer()
    }

    /// Sends one raw [`AgentRequest`] and reads the [`AgentResponse`].
    pub async fn request(&mut self, req: AgentRequest) -> Result<AgentResponse> {
        self.stream.send(&req).await?;
        self.stream
            .recv::<AgentResponse>()
            .await?
            .ok_or_else(|| AgentError::Ipc("agent closed IPC connection unexpectedly".into()))
    }

    /// Queries the daemon's current lock and session status.
    pub async fn status(&mut self) -> Result<AgentStatus> {
        match self.request(AgentRequest::Status).await? {
            AgentResponse::Status(s) => Ok(s),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to Status: {other:?}"
            ))),
        }
    }

    /// Unlocks the daemon with a passphrase.
    pub async fn unlock_passphrase(
        &mut self,
        passphrase: impl Into<String>,
        profile_did: Option<String>,
        idle_ttl_secs: Option<u64>,
    ) -> Result<AgentStatus> {
        let req = AgentRequest::Unlock {
            method: UnlockMethod::Passphrase {
                passphrase: passphrase.into(),
            },
            profile_did,
            idle_ttl_secs,
        };
        match self.request(req).await? {
            AgentResponse::Status(s) => Ok(s),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to Unlock: {other:?}"
            ))),
        }
    }

    /// Unlocks the daemon with an external 32-byte device key.
    pub async fn unlock_device_key(
        &mut self,
        key: [u8; 32],
        profile_did: Option<String>,
        idle_ttl_secs: Option<u64>,
    ) -> Result<AgentStatus> {
        let key_b64 = Zeroizing::new(BASE64_URL.encode(key));
        let req = AgentRequest::Unlock {
            method: UnlockMethod::DeviceKey {
                key_b64: (*key_b64).clone(),
            },
            profile_did,
            idle_ttl_secs,
        };
        match self.request(req).await? {
            AgentResponse::Status(s) => Ok(s),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to Unlock: {other:?}"
            ))),
        }
    }

    /// Unlocks the daemon using its configured OS or FIDO2 `KeyProtector`.
    pub async fn unlock_with_protector(
        &mut self,
        profile_did: Option<String>,
        idle_ttl_secs: Option<u64>,
    ) -> Result<AgentStatus> {
        let req = AgentRequest::Unlock {
            method: UnlockMethod::SystemProtector,
            profile_did,
            idle_ttl_secs,
        };
        match self.request(req).await? {
            AgentResponse::Status(s) => Ok(s),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to Unlock: {other:?}"
            ))),
        }
    }

    /// Immediately locks the daemon and zeroizes unlocked memory.
    pub async fn lock(&mut self) -> Result<()> {
        match self.request(AgentRequest::Lock).await? {
            AgentResponse::Ok => Ok(()),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to Lock: {other:?}"
            ))),
        }
    }

    /// Lists multi-account profiles stored in the unlocked keyring.
    pub async fn list_profiles(&mut self) -> Result<(Vec<ProfileInfo>, Option<String>)> {
        match self.request(AgentRequest::ListProfiles).await? {
            AgentResponse::Profiles {
                profiles,
                active_did,
            } => Ok((profiles, active_did)),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to ListProfiles: {other:?}"
            ))),
        }
    }

    /// Switches the active profile to `did`.
    pub async fn switch_profile(&mut self, did: impl Into<String>) -> Result<()> {
        match self
            .request(AgentRequest::SwitchProfile { did: did.into() })
            .await?
        {
            AgentResponse::Ok => Ok(()),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to SwitchProfile: {other:?}"
            ))),
        }
    }

    /// Lists vaults visible to the active account.
    pub async fn list_vaults(&mut self) -> Result<Vec<VaultSummary>> {
        match self.request(AgentRequest::ListVaults).await? {
            AgentResponse::Vaults { vaults } => Ok(vaults),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to ListVaults: {other:?}"
            ))),
        }
    }

    /// Resolves a vault name or `at:space/...` reference to one vault. Fails,
    /// rather than passing over it, when a vault that may carry the name
    /// cannot be opened.
    pub async fn resolve_vault(&mut self, vault: impl Into<String>) -> Result<VaultSummary> {
        match self
            .request(AgentRequest::ResolveVault {
                vault: vault.into(),
            })
            .await?
        {
            AgentResponse::Vaults { mut vaults } if vaults.len() == 1 => Ok(vaults.remove(0)),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to ResolveVault: {other:?}"
            ))),
        }
    }

    /// Searches the encrypted local item index.
    pub async fn search_items(
        &mut self,
        vault: Option<String>,
        query: impl Into<String>,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<ItemSearchResult>> {
        match self
            .request(AgentRequest::SearchItems {
                vault,
                query: query.into(),
                include_archived,
                include_trashed,
            })
            .await?
        {
            AgentResponse::SearchResults { items } => Ok(items),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to SearchItems: {other:?}"
            ))),
        }
    }

    /// Fetches and evaluates a decrypted item.
    pub async fn get_item(
        &mut self,
        vault: impl Into<String>,
        name_or_id: impl Into<String>,
    ) -> Result<ItemDetail> {
        match self
            .request(AgentRequest::GetItem {
                vault: vault.into(),
                name_or_id: name_or_id.into(),
            })
            .await?
        {
            AgentResponse::Item(detail) => Ok(detail),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to GetItem: {other:?}"
            ))),
        }
    }

    /// Creates or updates an item in `vault`. Returns `(vault_ref, item_id, version)`.
    pub async fn put_item(
        &mut self,
        vault: impl Into<String>,
        item: PutItemPayload,
    ) -> Result<(String, String, u64)> {
        match self
            .request(AgentRequest::PutItem {
                vault: vault.into(),
                item,
            })
            .await?
        {
            AgentResponse::ItemSaved {
                vault,
                item_id,
                version,
            } => Ok((vault, item_id, version)),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to PutItem: {other:?}"
            ))),
        }
    }

    /// Copies a secret to the clipboard through the agent, which marks it
    /// concealed and wipes it after a short time and on every lock.
    pub async fn copy_secret(&mut self, text: impl Into<String>) -> Result<()> {
        match self
            .request(AgentRequest::CopySecret { text: text.into() })
            .await?
        {
            AgentResponse::Ok => Ok(()),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to CopySecret: {other:?}"
            ))),
        }
    }

    /// Generates a live RFC 6238 TOTP code for an item.
    pub async fn get_totp(
        &mut self,
        vault: impl Into<String>,
        name_or_id: impl Into<String>,
    ) -> Result<TotpResult> {
        match self
            .request(AgentRequest::GetTotp {
                vault: vault.into(),
                name_or_id: name_or_id.into(),
            })
            .await?
        {
            AgentResponse::Totp(t) => Ok(t),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to GetTotp: {other:?}"
            ))),
        }
    }

    /// Evaluates and returns validated environment variables for `vault`.
    pub async fn env_for_vault(&mut self, vault: impl Into<String>) -> Result<EnvResult> {
        match self
            .request(AgentRequest::EnvForVault {
                vault: vault.into(),
            })
            .await?
        {
            AgentResponse::Env(e) => Ok(e),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to EnvForVault: {other:?}"
            ))),
        }
    }

    /// Creates a `WebAuthn` passkey in `vault`.
    pub async fn create_passkey(
        &mut self,
        vault: impl Into<String>,
        request: PasskeyCreatePayload,
    ) -> Result<PasskeyCreatedResult> {
        match self
            .request(AgentRequest::CreatePasskey {
                vault: vault.into(),
                request,
            })
            .await?
        {
            AgentResponse::PasskeyCreated(res) => Ok(res),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to CreatePasskey: {other:?}"
            ))),
        }
    }

    /// Finds and signs a `WebAuthn` passkey assertion.
    pub async fn get_passkey_assertion(
        &mut self,
        vault: Option<String>,
        request: PasskeyAssertionPayload,
    ) -> Result<PasskeyAssertionResult> {
        match self
            .request(AgentRequest::GetPasskeyAssertion { vault, request })
            .await?
        {
            AgentResponse::PasskeyAssertion(res) => Ok(res),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to GetPasskeyAssertion: {other:?}"
            ))),
        }
    }

    /// Lists, queries, or confirms 6-digit SAS Native Messaging pairing codes.
    pub async fn pairing_code(
        &mut self,
        action: PairingCodeAction,
    ) -> Result<(Vec<PendingPairing>, bool)> {
        match self.request(AgentRequest::PairingCode { action }).await? {
            AgentResponse::Pairing { pending, confirmed } => Ok((pending, confirmed)),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to PairingCode: {other:?}"
            ))),
        }
    }

    /// Requests interactive or policy approval for a sensitive operation.
    pub async fn approve_action(
        &mut self,
        action: ActionKind,
        summary: impl Into<String>,
        origin: Option<String>,
        vault: Option<String>,
        item: Option<String>,
        confirm_code: Option<String>,
    ) -> Result<ActionApproval> {
        match self
            .request(AgentRequest::ApproveAction {
                action,
                summary: summary.into(),
                origin,
                vault,
                item,
                confirm_code,
            })
            .await?
        {
            AgentResponse::Approval(a) => Ok(a),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to ApproveAction: {other:?}"
            ))),
        }
    }

    /// Lists unlocked active `#SshKey` identities visible to the SSH agent.
    pub async fn list_identities(&mut self) -> Result<Vec<SshIdentity>> {
        match self.request(AgentRequest::ListSshIdentities).await? {
            AgentResponse::SshIdentities { identities } => Ok(identities),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to ListSshIdentities: {other:?}"
            ))),
        }
    }

    /// Requests an SSH signature (`SSHSIG` armor when `namespace` is `Some`,
    /// or raw base64 SSH wire signature blob otherwise).
    pub async fn ssh_sign(&mut self, payload: SshSignPayload) -> Result<SshSignResult> {
        match self.request(AgentRequest::SshSign(payload)).await? {
            AgentResponse::SshSign(s) => Ok(s),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to SshSign: {other:?}"
            ))),
        }
    }

    /// Signs raw challenge bytes using the `#SshKey` matching `key_id` (item
    /// name, item ID, `SHA256:...` fingerprint, or base64 public blob) and
    /// `OpenSSH` wire `flags`, returning the raw SSH wire signature blob.
    pub async fn sign_with_key(
        &mut self,
        key_id: impl Into<String>,
        data: &[u8],
        flags: u32,
    ) -> Result<Vec<u8>> {
        self.sign_with_key_for(key_id, data, flags, None).await
    }

    /// Like [`Self::sign_with_key`], for a relay that signs on behalf of
    /// `requested_by`. The agent believes the claim only when this relay runs
    /// a trusted executable (by default the agent's own); it then checks that
    /// process against its peer policy and names it, as unverified, after
    /// this relay in the approval prompt.
    pub async fn sign_with_key_for(
        &mut self,
        key_id: impl Into<String>,
        data: &[u8],
        flags: u32,
        requested_by: Option<&PeerIdentity>,
    ) -> Result<Vec<u8>> {
        let data_b64 = Zeroizing::new(BASE64_STD.encode(data));
        let req = AgentRequest::SshSignRaw {
            key_id: key_id.into(),
            data_b64: (*data_b64).clone(),
            flags,
            requested_by: requested_by.map(ForwardedPeer::from_peer),
        };
        match self.request(req).await? {
            AgentResponse::SshSignRaw { signature_b64 } => BASE64_STD
                .decode(signature_b64.as_bytes())
                .map_err(|e| AgentError::Protocol(format!("invalid base64 SSH signature: {e}"))),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to SshSignRaw: {other:?}"
            ))),
        }
    }

    /// Signs a Git commit/tag payload through the agent, returning standard
    /// `-----BEGIN SSH SIGNATURE-----` (`SSHSIG` v1, namespace `"git"`).
    pub async fn sign_git_commit_payload(
        &mut self,
        key_id: impl Into<String>,
        payload: &[u8],
        hash_alg: SshSigHashAlgorithm,
    ) -> Result<String> {
        let selector = key_id.into();
        let identities = self.list_identities().await?;
        let identity = resolve_unique_identity(&identities, &selector)?.clone();
        let signed_data = build_sshsig_signed_data("git", hash_alg, payload)?;
        let flags = match identity.algorithm {
            SshKeyAlgorithm::Rsa => return Err(AgentError::Unsupported(RSA_DEFERRED_MSG.into())),
            SshKeyAlgorithm::Mldsa44Ed25519
            | SshKeyAlgorithm::Ed25519
            | SshKeyAlgorithm::EcdsaNistP256 => 0,
        };
        let sig_blob = self
            .sign_with_key(&identity.fingerprint_sha256, &signed_data, flags)
            .await?;
        create_ssh_sig_armor(&identity.public_blob, "git", hash_alg, &sig_blob)
    }

    /// Relays an E2E-encrypted Native Messaging frame to the daemon.
    pub async fn nmh_exchange(
        &mut self,
        origin: impl Into<String>,
        message: NmhWireMessage,
    ) -> Result<NmhWireMessage> {
        match self
            .request(AgentRequest::NmhExchange {
                origin: origin.into(),
                message,
            })
            .await?
        {
            AgentResponse::NmhExchange(m) => Ok(m),
            AgentResponse::Error { code, message } => Err(AgentError::from_wire(code, message)),
            other => Err(AgentError::Protocol(format!(
                "unexpected response to NmhExchange: {other:?}"
            ))),
        }
    }
}
