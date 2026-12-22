//! Account recovery credentials live outside the vault. Platform callbacks
//! run on a blocking worker and must use a trusted local credential manager.

use std::sync::Arc;

use dern_core::crypto::SymmetricKey;
use dern_core::encoding::{Bytes, sha256};
use dern_core::passkey::PasskeyAssertionResponse;
use dern_core::ports::{Publisher as _, SystemClock};
use dern_core::recovery_prf::{Challenge, MAX_FACTORS, Proof};
use dern_core::vault::VaultRef;
use dern_cue::{CueEvaluator, core_types};
use zeroize::Zeroizing;

use crate::{
    AccountInfo, AccountProfile, DernClient, DernError, DeviceEvent, DeviceState, Keyring,
    KeyringContents, MobileEngine, PERSONAL_SKEY, Protection, Result, SetupListener,
    default_profile_label, nsid, session_config,
};
use dern_core::engine::RecoveryRotation;
use dern_core::fsm::StateMachine as _;

/// Owned vaults a recovery change could not rotate (`vault: reason`). The
/// change itself has already taken effect, so these are reported with the
/// success, not as an error: retrying the change would fail.
/// Adds a newly set-up account to the keyring as it is on disk now. The
/// passkey prompts took their time since it was first read, and a newer
/// sign-in or setting may have been stored meanwhile. On a `fresh` device
/// `db_key` is the key its new trust store was opened with.
fn add_new_profile(
    stored: &mut KeyringContents,
    profile: AccountProfile,
    fresh: bool,
    db_key: SymmetricKey,
) -> dern_core::Result<KeyringContents> {
    stored.sync_active_profile();
    if stored.profiles().is_empty() && stored.identity.is_none() {
        stored.db_key = db_key;
    } else if fresh {
        return Err(dern_core::Error::Protocol(
            "another account was set up here meanwhile; try again".into(),
        ));
    }
    let did = profile.did.clone();
    if stored.profile(&did).is_some_and(|p| p.identity.is_some()) {
        return Err(dern_core::Error::Protocol(
            "account already set up on this device".into(),
        ));
    }
    stored.add_profile(profile)?;
    stored.switch_profile(&did)?;
    Ok(stored.clone())
}

fn unrotated_vaults(outcome: RecoveryRotation) -> Vec<String> {
    outcome
        .failed
        .into_iter()
        .map(|(vault, reason)| format!("{vault}: {reason}"))
        .collect()
}

/// Stable settings bundled with the app. Never take these from the PDS.
#[derive(uniffi::Record)]
pub struct RecoverySettings {
    /// Domain associated with the native application.
    pub rp_id: String,
    /// Exact origin of this signed application.
    pub origin: String,
    /// Local display name. The public certificate carries a generic label.
    pub device_name: String,
    /// Original APK signer verified by Android for a currently pinned Play installation.
    pub android_original_origin: Option<String>,
}

impl RecoverySettings {
    fn challenge<'a>(&'a self, did: &'a str) -> Result<Challenge<'a>> {
        let challenge = Challenge::new(did, &self.rp_id, &self.origin);
        match self.android_original_origin.as_deref() {
            Some(original) => Ok(challenge.with_android_original(original)?),
            None => Ok(challenge),
        }
    }
}

/// Requested account operation. Recovery never creates a new identity.
#[derive(uniffi::Enum)]
pub enum PasskeySetup {
    /// Register distinct credentials, preferably with independent providers.
    Create {
        /// Number of registration and verification ceremonies.
        count: u8,
    },
    /// Ask for a single existing discoverable passkey.
    Recover,
}

/// Public metadata only. Handles are account-scoped, never raw credential IDs.
#[derive(uniffi::Record)]
pub struct RecoveryPasskeys {
    /// Signed snapshot identifier to carry across confirmation.
    pub revision: String,
    /// Ordered credential handles.
    pub handles: Vec<String>,
}

/// What [`DernClient::manage_recovery_passkey`] did.
#[derive(uniffi::Record)]
pub struct RecoveryPasskeyResult {
    /// The verified passkey's handle, for a test. Edits return none.
    pub handle: Option<String>,
    /// Owned vaults whose keys could not be rotated after the change took
    /// effect (`vault: reason`). Rotate them again.
    pub failed_vaults: Vec<String>,
}

/// A single user-confirmed change to the signed recovery set.
#[derive(uniffi::Enum, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAction {
    /// Identify a working passkey without changing recovery.
    Test,
    /// Append one credential, preserving all existing envelopes.
    Add,
    /// Retire the selected credential and enrol one new credential.
    Replace,
    /// Retire the selected credential and retain all others.
    Remove,
}

/// Local platform assertion. Never log, persist or send this to a server.
#[derive(uniffi::Record)]
pub struct RecoveryAssertion {
    /// Raw credential ID.
    pub id: Vec<u8>,
    /// Attestation object from registration. Empty on recovery.
    pub attestation: Vec<u8>,
    /// Raw signed authenticator data.
    pub authenticator_data: Vec<u8>,
    /// Original signed client data.
    pub client_data_json: String,
    /// Assertion signature.
    pub signature: Vec<u8>,
    /// Raw first PRF extension output.
    pub prf: Vec<u8>,
}

/// Adapter supplied by the native app. Dispatch UI operations to its main thread.
#[uniffi::export(with_foreign)]
pub trait RecoveryProvider: Send + Sync {
    /// When registering, create a new discoverable credential with a unique
    /// random user handle, then assert with that exact credential. Require UV
    /// and PRF support. Return None on cancellation or missing capability.
    fn assert_passkey(
        &self,
        rp_id: String,
        register: bool,
        challenge: Vec<u8>,
        prf_input: Vec<u8>,
    ) -> Option<RecoveryAssertion>;
}

async fn request(
    provider: Arc<dyn RecoveryProvider>,
    settings: &RecoverySettings,
    challenge: &Challenge<'_>,
    register: bool,
) -> Result<(PasskeyAssertionResponse, Bytes, Zeroizing<Vec<u8>>)> {
    if settings.rp_id != dern_core::recovery_prf::RP_ID
        || !(settings.origin == dern_core::recovery_prf::ORIGIN
            || settings.origin.starts_with("android:apk-key-hash:"))
    {
        return Err(DernError::new("untrusted recovery origin"));
    }
    let rp = settings.rp_id.clone();
    let nonce = challenge.nonce().to_vec();
    let input = challenge.input().to_vec();
    let raw =
        tokio::task::spawn_blocking(move || provider.assert_passkey(rp, register, nonce, input))
            .await
            .map_err(|_| DernError::new("passkey provider failed"))?
            .ok_or_else(|| DernError::new("passkey cancelled or PRF unavailable"))?;
    let output = Zeroizing::new(raw.prf);
    let assertion = PasskeyAssertionResponse {
        credential_id: Bytes(raw.id),
        rp_id: settings.rp_id.clone(),
        user_handle: Bytes::default(),
        authenticator_data: Bytes(raw.authenticator_data),
        client_data_hash: sha256(raw.client_data_json.as_bytes()),
        client_data_json: raw.client_data_json,
        signature: Bytes(raw.signature),
        authenticator_attachment: String::new(),
    };
    let key = if register {
        dern_core::passkey::registration_key(
            &raw.attestation,
            &settings.rp_id,
            assertion.credential_id.as_slice(),
        )?
    } else {
        Bytes::default()
    };
    Ok((assertion, key, output))
}

/// Profile and any vaults that could not be opened on this device.
#[derive(uniffi::Record)]
pub struct PasskeySetupResult {
    /// Newly activated account.
    pub account: AccountInfo,
    /// Vault references requiring follow-up.
    pub unavailable: Vec<String>,
}

impl DernClient {
    fn claim_recovery(&self) -> Result<tokio::sync::MutexGuard<'_, ()>> {
        self.recovery_operation
            .try_lock()
            .map_err(|_| DernError::new("Finish the existing recovery operation first."))
    }

    async fn require_same_unlocked_engine(
        &self,
        generation: u64,
        engine: &Arc<MobileEngine>,
    ) -> Result<()> {
        let current = self.engine().await?;
        if !self.unlocked_since(generation) || !Arc::ptr_eq(engine, &current) {
            return Err(DernError::new("The active session changed. Please retry."));
        }
        Ok(())
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Show the latest signed recovery set for the active account.
    pub async fn recovery_passkeys(&self) -> Result<RecoveryPasskeys> {
        let edit = self
            .engine()
            .await?
            .recovery_edit(dern_core::recovery_prf::RP_ID)
            .await?;
        Ok(RecoveryPasskeys {
            revision: edit.revision(),
            handles: edit.handles(),
        })
    }

    /// Use only native assertions. No secret material crosses into the UI.
    /// Test returns the matching handle. Edits return no handle, and the
    /// owned vaults a retirement could not rotate.
    pub async fn manage_recovery_passkey(
        &self,
        action: RecoveryAction,
        revision: String,
        target: Option<String>,
        settings: RecoverySettings,
        provider: Arc<dyn RecoveryProvider>,
    ) -> Result<RecoveryPasskeyResult> {
        let _operation = self.claim_recovery()?;
        let generation = self.lock_generation();
        let engine = self.engine().await?;
        let mut edit = engine.recovery_edit(&settings.rp_id).await?;
        edit.check_revision(&revision)?;
        let handles = edit.handles();
        let retiring = matches!(action, RecoveryAction::Replace | RecoveryAction::Remove);
        if retiring != target.is_some() || target.as_ref().is_some_and(|id| !handles.contains(id)) {
            return Err(DernError::new("Choose a current recovery passkey."));
        }
        if action == RecoveryAction::Remove && handles.len() == 1 {
            return Err(DernError::new("Keep at least one recovery passkey."));
        }
        if action == RecoveryAction::Add && handles.len() >= MAX_FACTORS {
            return Err(DernError::new("Maximum recovery passkeys reached."));
        }
        let challenge = || settings.challenge(&engine.identity().did);
        let count = if retiring {
            (handles.len() - 1).max(1)
        } else {
            1
        };
        for _ in 0..count {
            let c = challenge()?;
            let (assertion, _, output) = request(provider.clone(), &settings, &c, false).await?;
            let handle = edit.prove(Proof {
                challenge: c,
                assertion: &assertion,
                output,
            })?;
            if action == RecoveryAction::Test {
                return Ok(RecoveryPasskeyResult {
                    handle: Some(handle),
                    failed_vaults: Vec::new(),
                });
            }
            if handles.len() > 1 && target.as_ref() == Some(&handle) {
                return Err(DernError::new("Verify a passkey you are keeping."));
            }
        }
        let new = if matches!(action, RecoveryAction::Add | RecoveryAction::Replace) {
            let c = challenge()?;
            let (assertion, key, output) = request(provider, &settings, &c, true).await?;
            Some(c.finish(&key, &assertion, output)?)
        } else {
            None
        };
        self.require_same_unlocked_engine(generation, &engine)
            .await?;
        let failed_vaults = match (target, new) {
            (Some(id), replacement) => unrotated_vaults(
                engine
                    .retire_recovery_passkey(edit, &id, replacement)
                    .await?,
            ),
            (None, Some(factor)) => {
                engine.add_recovery_passkey(edit, factor).await?;
                Vec::new()
            }
            (None, None) => return Err(DernError::new("Missing recovery credential.")),
        };
        Ok(RecoveryPasskeyResult {
            handle: None,
            failed_vaults,
        })
    }

    /// Require fresh user verification before revoking a device.
    pub async fn revoke_device_with_passkey(
        &self,
        device_id: String,
        settings: RecoverySettings,
        provider: Arc<dyn RecoveryProvider>,
    ) -> Result<crate::RevokeDeviceResult> {
        let _operation = self.claim_recovery()?;
        let generation = self.lock_generation();
        let engine = self.engine().await?;
        let challenge = settings.challenge(&engine.identity().did)?;
        let (assertion, _, output) = request(provider, &settings, &challenge, false).await?;
        self.require_same_unlocked_engine(generation, &engine)
            .await?;
        let keys = engine
            .authorise_passkey(Proof {
                challenge,
                assertion: &assertion,
                output,
            })
            .await?;
        crate::revoke_with_account(&engine, &keys, &device_id).await
    }

    /// Replace all credentials with freshly registered ones and rotate owned
    /// vaults. Returns the owned vaults that could not be rotated
    /// (`vault: reason`); the replacement has taken effect either way.
    pub async fn replace_passkeys(
        &self,
        count: u8,
        settings: RecoverySettings,
        provider: Arc<dyn RecoveryProvider>,
    ) -> Result<Vec<String>> {
        if !(1..=MAX_FACTORS).contains(&usize::from(count)) {
            return Err(DernError::new("invalid credential count"));
        }
        let _operation = self.claim_recovery()?;
        let generation = self.lock_generation();
        let engine = self.engine().await?;
        let challenge = || settings.challenge(&engine.identity().did);
        let c = challenge()?;
        let (assertion, _, output) = request(provider.clone(), &settings, &c, false).await?;
        self.require_same_unlocked_engine(generation, &engine)
            .await?;
        let mut factors = Vec::new();
        for _ in 0..count {
            let next = challenge()?;
            let (a, key, prf) = request(provider.clone(), &settings, &next, true).await?;
            self.require_same_unlocked_engine(generation, &engine)
                .await?;
            factors.push(next.finish(&key, &a, prf)?);
        }
        let outcome = engine
            .replace_passkeys(
                Proof {
                    challenge: c,
                    assertion: &assertion,
                    output,
                },
                &settings.rp_id,
                &factors,
            )
            .await?;
        Ok(unrotated_vaults(outcome))
    }

    /// Use OAuth for transport and the platform's PRF-capable passkeys for account recovery.
    pub async fn setup_with_passkeys(
        &self,
        handle: String,
        settings: RecoverySettings,
        mode: PasskeySetup,
        protection: Protection,
        listener: Arc<dyn SetupListener>,
        provider: Arc<dyn RecoveryProvider>,
    ) -> Result<PasskeySetupResult> {
        let generation = self.lock_generation();
        let protection = Zeroizing::new(protection);
        let (_, contents) = self.fresh_keyring(&protection).await?;
        let fresh = contents.profiles().is_empty() && contents.identity.is_none();
        let net = self.sign_in(&handle, listener.as_ref()).await?;
        let did = net.did().to_owned();
        if contents.profile(&did).is_some_and(|p| p.identity.is_some()) {
            return Err(DernError::new("account already set up on this device"));
        }
        let session = session_config(&net, &handle).await;
        let store = self.store(&contents).await?;
        let challenge = || settings.challenge(&did);
        let (engine, failed) = match mode {
            PasskeySetup::Create { count } => {
                if !(1..=MAX_FACTORS).contains(&usize::from(count)) {
                    return Err(DernError::new("invalid recovery credential count"));
                }
                MobileEngine::ensure_new_account(&net).await?;
                let mut factors = Vec::new();
                for _ in 0..count {
                    let c = challenge()?;
                    let (assertion, key, output) =
                        request(provider.clone(), &settings, &c, true).await?;
                    factors.push(c.finish(&key, &assertion, output)?);
                }
                let engine = MobileEngine::init_with_passkeys(
                    net,
                    store,
                    SystemClock,
                    &settings.rp_id,
                    &factors,
                    &settings.device_name,
                )
                .await?;
                (engine, Vec::new())
            }
            PasskeySetup::Recover => {
                let c = challenge()?;
                let (assertion, _, output) = request(provider, &settings, &c, false).await?;
                let proof = Proof {
                    challenge: c,
                    assertion: &assertion,
                    output,
                };
                MobileEngine::recover_with_passkey(
                    net,
                    store,
                    SystemClock,
                    proof,
                    &settings.device_name,
                    None,
                )
                .await?
            }
        };
        let me = engine.identity().clone();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: me.did.clone(),
                device: me.device.id(),
            })?
            .0;
        let label = default_profile_label(Some(&session), fresh);
        let profile = AccountProfile::new(label, did.clone(), Some(me), state, Some(session));
        let path = self.keyring_path();
        let protector = protection.protector()?;
        let db_key = contents.db_key.clone();
        let contents = tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector)
                .update(|stored| add_new_profile(stored, profile, fresh, db_key))
        })
        .await
        .map_err(|_| DernError::new("keyring save failed"))??;
        if matches!(mode, PasskeySetup::Create { .. }) {
            let personal = VaultRef::parse(&format!(
                "at:space/{did}/{}/{PERSONAL_SKEY}",
                nsid::VAULT_SPACE
            ))?;
            let module = core_types::module_with(&core_types::names())
                .map_err(|_| DernError::new("invalid core types"))?;
            engine
                .with_evaluator(Arc::new(CueEvaluator))
                .put_config(&personal, module, None)
                .await?;
        }
        // A fresh device's set-up survives a lock; adding an account to an
        // unlocked device does not.
        let generation = (!fresh).then_some(generation);
        let account = self.activate(contents, protection, generation).await?;
        Ok(PasskeySetupResult {
            account,
            unavailable: failed.into_iter().map(|(v, _)| v.to_string()).collect(),
        })
    }
}
