//! Mobile `WebAuthn` Level 3 passkeys and FIDO Alliance CXF portability APIs
//! for Android Credential Manager and iOS `ASCredentialProviderViewController`.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use dern_core::encoding::{Bytes, b64, sha256, unb64};
use dern_core::engine::{Engine, PasskeyEntry};
use dern_core::export_auth::{ExportAuthorization, ExportFormat};
use dern_core::passkey::{
    DEFAULT_PUB_KEY_CRED_PARAMS, PasskeyCreateRequest, PasskeyGetRequest, validate_rp_id,
};
use dern_core::ports::{Clock, Network, TrustStore};
use dern_core::vault::VaultRef;
use serde::Deserialize;
use zeroize::Zeroizing;

use crate::{DernClient, DernError, Protection, ReauthTicket, Result};

const ASSET_LINKS_MAX_BYTES: usize = 512 * 1024;
const ASSET_LINKS_TIMEOUT: Duration = Duration::from_secs(8);
const ASSET_LINKS_CACHE_TTL: Duration = Duration::from_secs(600);
const ASSET_LINKS_CACHE_MAX: usize = 128;
const ASSET_LINKS_RELATION: &str = "delegate_permission/common.get_login_creds";

/// Result of verifying `https://<rpId>/.well-known/assetlinks.json` for a
/// native Android caller and computing its `android:apk-key-hash:` origin.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssetLinksResult {
    /// Whether the app and signing certificate are authorized for `rp_id`.
    pub authorized: bool,
    /// Canonical `android:apk-key-hash:<b64url>` origin for the active signer.
    pub origin: String,
    /// Normalized 64-hex SHA-256 certificate digest that matched, if authorized.
    pub matched_fingerprint: Option<String>,
    /// Human-readable rejection reason when `authorized` is `false`.
    pub reason: Option<String>,
}

/// Non-secret summary of a stored passkey credential (`#Passkey` or attached
/// to `#Login`) for Credential Manager / `ASCredentialIdentityStore` indexing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeySummary {
    /// Vault reference (`at:space/...`) where the item or shared link lives.
    pub vault: String,
    /// Decrypted vault display name.
    pub vault_name: String,
    /// Stable item identifier.
    pub item_id: String,
    /// Item display name.
    pub item_name: String,
    /// Relying Party domain identifier (`rpId`).
    pub rp_id: String,
    /// Optional Relying Party display name.
    pub rp_name: Option<String>,
    /// Base64url-encoded credential identifier.
    pub credential_id_b64: String,
    /// Base64url-encoded `WebAuthn` user handle.
    pub user_handle_b64: String,
    /// Account username (`user.name`).
    pub user_name: String,
    /// Optional user display name (`user.displayName`).
    pub user_display_name: Option<String>,
    /// COSE algorithm identifier (`-7` ES256, `-8` `EdDSA`, `-257` RS256).
    pub algorithm: i64,
    /// Signature counter.
    pub sign_count: u32,
    /// `true` when attached to a `#Login` item rather than standalone `#Passkey`.
    pub attached: bool,
    /// Whether the item is flagged `needs_rotation`.
    pub needs_rotation: bool,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
    /// Last updated timestamp in Unix seconds.
    pub updated_at: u64,
}

/// Parameters for creating and vault-sealing a new `WebAuthn` passkey.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyCreateParams {
    /// Target vault (`at:space/...` reference or vault name).
    pub vault: String,
    /// Relying Party ID (domain, e.g. `"github.com"`).
    pub rp_id: String,
    /// Optional Relying Party display name.
    pub rp_name: Option<String>,
    /// Calling origin (`https://...`, `android:apk-key-hash:...`, or `ios:...`).
    pub origin: String,
    /// Base64url-encoded `WebAuthn` `user.id`.
    pub user_handle_b64: String,
    /// Account username (`user.name`).
    pub user_name: String,
    /// Optional user display name.
    pub user_display_name: Option<String>,
    /// Base64url-encoded `WebAuthn` challenge.
    pub challenge_b64: String,
    /// Ordered COSE algorithm IDs (`[-7, -8]` if empty).
    pub pub_key_cred_params: Vec<i64>,
    /// Base64url credential IDs excluded from registration.
    pub exclude_credentials_b64: Vec<String>,
    /// Optional display name when creating a standalone `#Passkey` item.
    pub item_name: Option<String>,
    /// Optional existing `#Login` item name or ID to attach the passkey onto.
    pub attach_to_login: Option<String>,
    /// Whether hardware `BiometricPrompt` `CryptoObject` user verification succeeded (`UV=1`).
    pub user_verified: bool,
}

/// `WebAuthn` registration output produced by [`DernClient::create_passkey`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyCreatedResult {
    /// Target vault reference (`at:space/...`).
    pub vault: String,
    /// Stored item identifier.
    pub item_id: String,
    /// Stored item name.
    pub item_name: String,
    /// Canonical Relying Party ID.
    pub rp_id: String,
    /// Base64url-encoded credential identifier.
    pub credential_id_b64: String,
    /// Base64url-encoded canonical CBOR `attestationObject`.
    pub attestation_object_b64: String,
    /// Base64url-encoded `authenticatorData`.
    pub authenticator_data_b64: String,
    /// Serialized `clientDataJSON` UTF-8 string.
    pub client_data_json: String,
    /// Base64url-encoded `clientDataJSON`.
    pub client_data_json_b64: String,
    /// Base64url-encoded canonical CBOR `COSE_Key` public key.
    pub public_key_cose_b64: String,
    /// Base64url-encoded X.509 `SubjectPublicKeyInfo` DER public key.
    pub public_key_spki_b64: String,
    /// Chosen COSE algorithm identifier (`-7` or `-8`).
    pub algorithm: i64,
    /// `WebAuthn` authenticator attachment (`"platform"`).
    pub authenticator_attachment: String,
    /// `WebAuthn` transports (`["internal", "hybrid"]`).
    pub transports: Vec<String>,
}

/// Parameters for signing a `WebAuthn` assertion via [`DernClient::assert_passkey`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyAssertionParams {
    /// Optional vault restriction (`at:space/...` reference or vault name).
    pub vault: Option<String>,
    /// Relying Party ID.
    pub rp_id: String,
    /// Calling origin (`https://...`, `android:apk-key-hash:...`, or `ios:...`).
    pub origin: String,
    /// Base64url-encoded challenge (optional when `client_data_hash_b64` is supplied).
    pub challenge_b64: String,
    /// Optional base64url `allowCredentials` filter (empty allows discoverable passkeys).
    pub allow_credentials_b64: Vec<String>,
    /// Optional precomputed 32-byte base64url `clientDataHash` (e.g. from iOS `ASCredentialProvider`).
    pub client_data_hash_b64: Option<String>,
    /// Optional item name or ID to disambiguate matching credentials.
    pub item_name_or_id: Option<String>,
    /// Whether hardware `BiometricPrompt` `CryptoObject` user verification succeeded (`UV=1`).
    pub user_verified: bool,
}

/// `WebAuthn` assertion output produced by [`DernClient::assert_passkey`].
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyAssertionResult {
    /// Vault holding the passkey (or shared link).
    pub vault: String,
    /// Item identifier holding the passkey.
    pub item_id: String,
    /// Item name holding the passkey.
    pub item_name: String,
    /// Canonical Relying Party ID.
    pub rp_id: String,
    /// Base64url-encoded credential identifier.
    pub credential_id_b64: String,
    /// Base64url-encoded `WebAuthn` `userHandle`.
    pub user_handle_b64: String,
    /// Base64url-encoded `authenticatorData`.
    pub authenticator_data_b64: String,
    /// Serialized `clientDataJSON` UTF-8 string (empty if `client_data_hash_b64` was provided).
    pub client_data_json: String,
    /// Base64url-encoded `clientDataJSON`.
    pub client_data_json_b64: String,
    /// Base64url-encoded 32-byte `clientDataHash`.
    pub client_data_hash_b64: String,
    /// Base64url-encoded assertion signature.
    pub signature_b64: String,
    /// Updated signature counter.
    pub sign_count: u32,
    /// `WebAuthn` authenticator attachment (`"platform"`).
    pub authenticator_attachment: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Creates a new `WebAuthn` passkey in `params.vault` (either as a standalone
    /// `#Passkey` item or attached to `params.attach_to_login`).
    pub async fn create_passkey(
        &self,
        params: PasskeyCreateParams,
    ) -> Result<PasskeyCreatedResult> {
        let started = self.lock_generation.start();
        let res = async {
            let engine = self.passkey_engine_since(started).await?;
            create_passkey_with(engine.as_ref(), params).await
        }
        .await;
        self.release(started, res).await
    }

    /// Lists stored passkeys across all readable cached/known vaults (or a
    /// single `vault`), optionally filtered by `rp_id`. Never returns private
    /// key material.
    pub async fn list_passkeys(
        &self,
        vault: Option<String>,
        rp_id: Option<String>,
    ) -> Result<Vec<PasskeySummary>> {
        let engine = self.engine().await?;
        list_passkeys_with(engine.as_ref(), vault.as_deref(), rp_id.as_deref()).await
    }

    /// Signs a `WebAuthn` assertion for `params` (validating `rp_id` and `origin`,
    /// honoring `allow_credentials_b64` and optional `client_data_hash_b64`, and
    /// incrementing `signCount` when online and writable).
    pub async fn assert_passkey(
        &self,
        params: PasskeyAssertionParams,
    ) -> Result<PasskeyAssertionResult> {
        let started = self.lock_generation.start();
        let res = async {
            let engine = self.passkey_engine_since(started).await?;
            assert_passkey_with(engine.as_ref(), params, true).await
        }
        .await;
        self.release(started, res).await
    }

    /// Exports passkey credentials from `vault` (or all vaults when `None`) as
    /// a FIDO Alliance Credential Exchange Format (CXF) JSON document, requiring
    /// fresh local keyring re-authentication (`protection`) and explicit risk
    /// acknowledgement.
    pub async fn export_passkeys_cxf(
        &self,
        vault: Option<String>,
        protection: Protection,
        acknowledged_risk: bool,
    ) -> Result<String> {
        let started = self.lock_generation.start();
        let json = async {
            let (auth, _, engine) = self
                .authorize_export(ExportFormat::FidoCxf, protection, acknowledged_risk)
                .await?;
            export_passkeys_cxf_with(engine.as_ref(), vault.as_deref(), true, &auth).await
        }
        .await;
        // Copied out of its wiped buffer only once no lock ran meanwhile.
        let json = self.release(started, json).await?;
        Ok((*json).clone())
    }

    /// [`Self::export_passkeys_cxf`] authorised by `reauth`, an
    /// [`crate::ReauthScope::Export`] ticket whose challenge recorded the
    /// user's risk acknowledgement, instead of the unlock secret and a
    /// separate acknowledgement flag.
    pub async fn export_passkeys_cxf_with_reauth(
        &self,
        vault: Option<String>,
        reauth: ReauthTicket,
    ) -> Result<String> {
        let started = self.lock_generation.start();
        let json = async {
            let (auth, _, engine) = self
                .authorize_export_with_reauth(ExportFormat::FidoCxf, &reauth)
                .await?;
            export_passkeys_cxf_with(engine.as_ref(), vault.as_deref(), true, &auth).await
        }
        .await;
        // Copied out of its wiped buffer only once no lock ran meanwhile.
        let json = self.release(started, json).await?;
        Ok((*json).clone())
    }

    /// [`Self::assert_passkey`] with the user-verified flag taken from a
    /// proof instead of the caller's word: `presence_signature` is the
    /// enrolled presence key's signature over
    /// [`crate::passkey_user_verification_message`] of
    /// `params.client_data_hash_b64`, made after a fresh biometric or
    /// device-credential check. With a valid signature the assertion is
    /// user-verified; with none it is not, whatever `params.user_verified`
    /// says; an invalid signature, or one without a client data hash, fails
    /// the call rather than quietly asserting without verification.
    pub async fn assert_passkey_with_presence(
        &self,
        mut params: PasskeyAssertionParams,
        presence_signature: Option<Vec<u8>>,
    ) -> Result<PasskeyAssertionResult> {
        let started = self.lock_generation.start();
        let res = async {
            params.user_verified = self
                .assertion_user_verified(params.client_data_hash_b64.as_deref(), presence_signature)
                .await?;
            let engine = self.passkey_engine_since(started).await?;
            assert_passkey_with(engine.as_ref(), params, true).await
        }
        .await;
        self.release(started, res).await
    }

    /// Imports passkey credentials from a FIDO Alliance CXF JSON document into
    /// `vault` as `#Passkey` items and returns their summaries.
    pub async fn import_passkeys_cxf(
        &self,
        vault: String,
        cxf_json: String,
    ) -> Result<Vec<PasskeySummary>> {
        let engine = self.engine().await?;
        let cxf_json = Zeroizing::new(cxf_json);
        import_passkeys_cxf_with(engine.as_ref(), &vault, &cxf_json).await
    }

    /// Deletes a standalone `#Passkey` item (or detaches an attached passkey
    /// from `#Login` without deleting its password).
    pub async fn delete_passkey(
        &self,
        vault: String,
        item_name_or_id: String,
        credential_id_b64: Option<String>,
    ) -> Result<()> {
        let engine = self.engine().await?;
        delete_passkey_in(
            &engine,
            &vault,
            &item_name_or_id,
            credential_id_b64.as_deref(),
        )
        .await
    }

    /// [`Self::delete_passkey`] that needs `reauth`, a
    /// [`crate::ReauthScope::DeletePasskey`] ticket, spent before anything
    /// is deleted.
    pub async fn delete_passkey_with_reauth(
        &self,
        vault: String,
        item_name_or_id: String,
        credential_id_b64: Option<String>,
        reauth: ReauthTicket,
    ) -> Result<()> {
        let engine = self
            .redeem_reauth(&reauth, dern_session::reauth::ReauthScope::DeletePasskey)
            .await?;
        delete_passkey_in(
            &engine,
            &vault,
            &item_name_or_id,
            credential_id_b64.as_deref(),
        )
        .await
    }
}

/// [`DernClient::delete_passkey`] on the account of `engine`.
async fn delete_passkey_in<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vault: &str,
    item_name_or_id: &str,
    credential_id_b64: Option<&str>,
) -> Result<()> {
    let vref = resolve_vault_arg(engine, vault, false).await?;
    let cid = credential_id_b64
        .map(|s| decode_b64_any(s, "credential_id_b64"))
        .transpose()?;
    engine
        .delete_passkey(&vref, item_name_or_id, cid.as_deref())
        .await?;
    Ok(())
}

impl DernClient {
    async fn passkey_engine_since(
        &self,
        started: dern_session::Guard,
    ) -> Result<std::sync::Arc<crate::MobileEngine>> {
        if !self.unlocked_since(started.value()) {
            return Err(crate::locked());
        }
        let engine = self.engine().await?;
        if !self.unlocked_since(started.value()) {
            return Err(crate::locked());
        }
        Ok(engine)
    }

    /// Refuses a user-verified flag on the client's word (S14) once the
    /// keyring holds a presence key: on such a device a verified user is
    /// one the presence key's signature vouches for, so a key that cannot
    /// sign, or a failed enrolment check, never falls back to a bool.
    /// Without a presence key (the Flutter app never enrols one) the flag
    /// is taken as before.
    async fn refuse_unproven_user_verification(&self, user_verified: bool) -> Result<()> {
        if user_verified && self.presence_key_enrolled().await? {
            return Err(DernError::new(
                "this device has a presence key: user verification must be its signature, not the app's word",
            ));
        }
        Ok(())
    }

    /// Whether an assertion over `client_data_hash_b64` is user-verified:
    /// not without `presence_signature`, yes with a valid one over
    /// [`dern_session::presence::user_verification_message`] of the hash,
    /// and an error for an invalid one or one without a hash.
    async fn assertion_user_verified(
        &self,
        client_data_hash_b64: Option<&str>,
        presence_signature: Option<Vec<u8>>,
    ) -> Result<bool> {
        let Some(signature) = presence_signature else {
            return Ok(false);
        };
        let hash = client_data_hash_b64.ok_or_else(|| {
            DernError::new("user verification needs the client data hash it vouches for")
        })?;
        let hash: [u8; 32] = decode_b64_any(hash, "client_data_hash_b64")?
            .try_into()
            .map_err(|_| DernError::new("client_data_hash_b64 must decode to exactly 32 bytes"))?;
        self.verify_presence(
            &dern_session::presence::user_verification_message(&hash),
            &signature,
        )
        .await?;
        Ok(true)
    }

    /// Whether a registration for `challenge_b64` is user-verified: not
    /// without `presence_signature`, yes with a valid one over
    /// [`dern_session::presence::registration_verification_message`] of the
    /// challenge, and an error for an invalid one.
    async fn registration_user_verified(
        &self,
        challenge_b64: &str,
        presence_signature: Option<Vec<u8>>,
    ) -> Result<bool> {
        let Some(signature) = presence_signature else {
            return Ok(false);
        };
        let challenge = decode_challenge_b64(challenge_b64)?;
        self.verify_presence(
            &dern_session::presence::registration_verification_message(&challenge),
            &signature,
        )
        .await?;
        Ok(true)
    }
}

/// Who asked for a passkey, as the platform verified it. Rust derives the
/// `WebAuthn` origin from it; a client never states the origin itself.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CallerInfo {
    /// A native Android app, by package and the SHA-256 digests of its
    /// signing certificates (current first, then past ones). Its origin is
    /// `android:apk-key-hash:` of the first, once the relying party's
    /// `assetlinks.json` authorizes the app.
    AndroidApp {
        /// The package name.
        package: String,
        /// The signing-certificate digests.
        cert_sha256s: Vec<String>,
        /// Whether the app has several signers, which must then all be
        /// authorized.
        multiple_signers: bool,
    },
    /// An Android browser (or Google Play services on its behalf) that
    /// states the page origin. The origin is used only when the package and
    /// a certificate are on Rust's privileged-browser list and the origin
    /// is an `https` origin of the relying party; otherwise the request is
    /// refused.
    AndroidBrowser {
        /// The package name.
        package: String,
        /// The signing-certificate digests, current and past.
        cert_sha256s: Vec<String>,
        /// The origin the browser stated.
        claimed_origin: String,
        /// Android's `Build.TYPE`: test-key signatures count only on
        /// `userdebug`.
        android_build_type: Option<String>,
    },
    /// The Apple platform, for the iOS credential provider extension: the
    /// system matched the requesting app or page to the relying party.
    /// The origin is `ios:webcredentials:<rpId>`.
    ApplePlatform,
    /// Dern itself, creating a passkey the user asked for in the app. The
    /// origin is `https://<rpId>`.
    InApp,
}

/// The `WebAuthn` origin of a request from `caller` for `rp_id`, or an
/// error when the caller may not act for that relying party.
async fn caller_origin(rp_id: &str, caller: CallerInfo) -> Result<String> {
    use dern_session::browsers::{apple_platform_origin, in_app_origin, privileged_browser_origin};
    let refused = |e: dern_session::browsers::CallerRefusal| DernError::new(e.to_string());
    match caller {
        CallerInfo::AndroidApp {
            package,
            cert_sha256s,
            multiple_signers,
        } => {
            let verified = verify_android_asset_links(
                rp_id.to_owned(),
                package,
                cert_sha256s,
                multiple_signers,
            )
            .await?;
            if verified.authorized {
                Ok(verified.origin)
            } else {
                Err(DernError::new(verified.reason.unwrap_or_else(|| {
                    "the calling app is not linked to this site".to_owned()
                })))
            }
        }
        CallerInfo::AndroidBrowser {
            package,
            cert_sha256s,
            claimed_origin,
            android_build_type,
        } => privileged_browser_origin(
            &package,
            &cert_sha256s,
            android_build_type.as_deref(),
            &claimed_origin,
            rp_id,
        )
        .map_err(refused),
        CallerInfo::ApplePlatform => apple_platform_origin(rp_id).map_err(refused),
        CallerInfo::InApp => in_app_origin(rp_id).map_err(refused),
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// [`DernClient::create_passkey`] for `caller`: the origin is derived
    /// in Rust from the verified caller, and `params.origin` is ignored. A
    /// caller that may not act for `params.rp_id` is refused before
    /// anything is created. `params.user_verified` is the client's word, so
    /// once the keyring holds a presence key a `true` is refused: user
    /// verification must then come through
    /// [`DernClient::create_passkey_for_caller_with_presence`].
    pub async fn create_passkey_for_caller(
        &self,
        mut params: PasskeyCreateParams,
        caller: CallerInfo,
    ) -> Result<PasskeyCreatedResult> {
        let started = self.lock_generation.start();
        let res = async {
            self.refuse_unproven_user_verification(params.user_verified)
                .await?;
            params.origin = caller_origin(&params.rp_id, caller).await?;
            let engine = self.passkey_engine_since(started).await?;
            create_passkey_with(engine.as_ref(), params).await
        }
        .await;
        self.release(started, res).await
    }

    /// [`DernClient::assert_passkey`] for `caller`: the origin is derived
    /// in Rust from the verified caller, and `params.origin` is ignored. A
    /// caller that may not act for `params.rp_id` is refused before
    /// anything is signed. `params.user_verified` is the client's word, so
    /// once the keyring holds a presence key a `true` is refused: user
    /// verification must then come through
    /// [`DernClient::assert_passkey_for_caller_with_presence`].
    pub async fn assert_passkey_for_caller(
        &self,
        mut params: PasskeyAssertionParams,
        caller: CallerInfo,
    ) -> Result<PasskeyAssertionResult> {
        let started = self.lock_generation.start();
        let res = async {
            self.refuse_unproven_user_verification(params.user_verified)
                .await?;
            params.origin = caller_origin(&params.rp_id, caller).await?;
            let engine = self.passkey_engine_since(started).await?;
            assert_passkey_with(engine.as_ref(), params, true).await
        }
        .await;
        self.release(started, res).await
    }

    /// [`DernClient::create_passkey_for_caller`] with the user-verified flag
    /// taken from a proof instead of `params.user_verified`:
    /// `presence_signature` is the enrolled presence key's signature over
    /// [`crate::passkey_registration_verification_message`] of
    /// `params.challenge_b64`, made after a fresh biometric or
    /// device-credential check. With a valid signature the registration is
    /// user-verified; with none it is not; an invalid signature fails the
    /// call before anything is created. The origin comes from `caller`.
    pub async fn create_passkey_for_caller_with_presence(
        &self,
        mut params: PasskeyCreateParams,
        caller: CallerInfo,
        presence_signature: Option<Vec<u8>>,
    ) -> Result<PasskeyCreatedResult> {
        let started = self.lock_generation.start();
        let res = async {
            params.origin = caller_origin(&params.rp_id, caller).await?;
            params.user_verified = self
                .registration_user_verified(&params.challenge_b64, presence_signature)
                .await?;
            let engine = self.passkey_engine_since(started).await?;
            create_passkey_with(engine.as_ref(), params).await
        }
        .await;
        self.release(started, res).await
    }

    /// [`DernClient::assert_passkey_for_caller`] with the user-verified flag
    /// taken from a proof, as [`DernClient::assert_passkey_with_presence`]
    /// takes it: the origin comes from `caller` and user verification from
    /// `presence_signature`, so neither is the client's word.
    pub async fn assert_passkey_for_caller_with_presence(
        &self,
        mut params: PasskeyAssertionParams,
        caller: CallerInfo,
        presence_signature: Option<Vec<u8>>,
    ) -> Result<PasskeyAssertionResult> {
        let started = self.lock_generation.start();
        let res = async {
            params.origin = caller_origin(&params.rp_id, caller).await?;
            params.user_verified = self
                .assertion_user_verified(params.client_data_hash_b64.as_deref(), presence_signature)
                .await?;
            let engine = self.passkey_engine_since(started).await?;
            assert_passkey_with(engine.as_ref(), params, true).await
        }
        .await;
        self.release(started, res).await
    }
}

/// The client data of an assertion a provider makes for a caller that gave
/// no client data hash, such as a native Android app.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyClientData {
    /// The `clientDataJSON` to return to the caller, base64url.
    pub client_data_json_b64: String,
    /// Its SHA-256, base64url: the hash the presence key's user
    /// verification signs and the assertion is made over.
    pub client_data_hash_b64: String,
}

/// The `clientDataJSON` of an assertion for `rp_id` over `challenge_b64`
/// from `caller`, with the origin derived in Rust from the caller as
/// [`DernClient::assert_passkey_for_caller_with_presence`] derives it. A
/// provider whose caller gave no client data hash calls this first, signs
/// [`crate::passkey_user_verification_message`] of the hash with the
/// presence key, then asserts with `client_data_hash_b64` set to the hash
/// and returns this JSON to the caller. A caller that may not act for
/// `rp_id` is refused.
#[uniffi::export(async_runtime = "tokio")]
pub async fn passkey_assertion_client_data(
    rp_id: String,
    challenge_b64: String,
    caller: CallerInfo,
) -> Result<PasskeyClientData> {
    let origin = caller_origin(&rp_id, caller).await?;
    let challenge = decode_b64_any(&challenge_b64, "challenge_b64")?;
    let json = dern_core::passkey::assertion_client_data_json(&rp_id, &challenge, &origin)?;
    let hash = sha256(json.as_bytes());
    Ok(PasskeyClientData {
        client_data_json_b64: b64(json.as_bytes()),
        client_data_hash_b64: b64(&hash),
    })
}

/// Rust's privileged-browser list in the JSON form `AndroidX`
/// `CallingAppInfo.getOrigin(privilegedAllowlist)` reads, so the app reads
/// the browser's stated origin with the same list Rust checks it against.
#[uniffi::export]
#[must_use]
pub fn privileged_browser_allowlist_json() -> String {
    use dern_session::browsers::TRUSTED_BROWSERS;
    let apps: Vec<serde_json::Value> = TRUSTED_BROWSERS
        .iter()
        .map(|browser| {
            let signatures: Vec<serde_json::Value> = browser
                .signatures
                .iter()
                .map(|signature| {
                    let colon_hex = signature
                        .sha256
                        .as_bytes()
                        .chunks(2)
                        .map(|pair| String::from_utf8_lossy(pair).to_ascii_uppercase())
                        .collect::<Vec<_>>()
                        .join(":");
                    serde_json::json!({
                        "build": signature.build.as_str(),
                        "cert_fingerprint_sha256": colon_hex,
                    })
                })
                .collect();
            serde_json::json!({
                "type": "android",
                "info": { "package_name": browser.package, "signatures": signatures },
            })
        })
        .collect();
    serde_json::json!({ "apps": apps }).to_string()
}

/// The version of Rust's trusted-browser list.
#[uniffi::export]
#[must_use]
pub fn trusted_browsers_version() -> u32 {
    dern_session::browsers::TRUSTED_BROWSERS_VERSION
}

/// Computes the canonical `android:apk-key-hash:<base64url>` origin from a
/// 64-hex (or colon-separated) APK signing certificate SHA-256 digest.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes String arguments by value.
pub fn android_apk_key_hash_origin(cert_sha256_hex: String) -> Result<String> {
    let bytes = decode_sha256_hex(&cert_sha256_hex)?;
    Ok(format!("android:apk-key-hash:{}", b64(&bytes)))
}

/// Verifies `https://<rp_id>/.well-known/assetlinks.json` for a native Android
/// app caller (`package_name` + active/historical APK signing certificate
/// SHA-256 digests) before creating or asserting a passkey.
#[uniffi::export(async_runtime = "tokio")]
pub async fn verify_android_asset_links(
    rp_id: String,
    package_name: String,
    cert_sha256s: Vec<String>,
    require_all_signers: bool,
) -> Result<AssetLinksResult> {
    let rp = validate_rp_id(&rp_id)?;
    let pkg = package_name.trim().to_owned();
    if pkg.is_empty() {
        return Err(DernError::new("calling package_name must not be empty"));
    }
    let normalized_certs = normalize_cert_list(&cert_sha256s)?;
    let origin = android_apk_key_hash_origin(normalized_certs[0].clone())?;
    if !is_safe_public_host(Some(&rp)) {
        return Ok(AssetLinksResult {
            authorized: false,
            origin,
            matched_fingerprint: None,
            reason: Some("assetlinks.json host is not a public domain".to_owned()),
        });
    }
    let cache_key = (
        rp.clone(),
        pkg.clone(),
        normalized_certs.clone(),
        require_all_signers,
    );
    if let Some(matched) = cached_asset_links_lookup(&cache_key) {
        return Ok(AssetLinksResult {
            authorized: true,
            origin,
            matched_fingerprint: Some(matched),
            reason: None,
        });
    }

    let url = format!("https://{rp}/.well-known/assetlinks.json");
    let json_str = match fetch_asset_links_body(&url).await {
        Ok(s) => s,
        Err(reason) => {
            return Ok(AssetLinksResult {
                authorized: false,
                origin,
                matched_fingerprint: None,
                reason: Some(reason),
            });
        }
    };
    match verify_asset_links_json(&json_str, &pkg, &normalized_certs, require_all_signers) {
        Ok(Some(matched)) => {
            cached_asset_links_insert(cache_key, matched.clone());
            Ok(AssetLinksResult {
                authorized: true,
                origin,
                matched_fingerprint: Some(matched),
                reason: None,
            })
        }
        Ok(None) => Ok(AssetLinksResult {
            authorized: false,
            origin,
            matched_fingerprint: None,
            reason: Some(format!(
                "package {pkg} and its signing certificate are not authorized for {rp} in assetlinks.json"
            )),
        }),
        Err(e) => Ok(AssetLinksResult {
            authorized: false,
            origin,
            matched_fingerprint: None,
            reason: Some(e.to_string()),
        }),
    }
}

async fn fetch_asset_links_body(url: &str) -> std::result::Result<String, String> {
    let client = dern_atproto::public_http_client()?;
    let mut current =
        url::Url::parse(url).map_err(|e| format!("invalid assetlinks URL {url}: {e}"))?;
    let mut resp = None;
    for hop in 0..=4 {
        validate_asset_links_url(&current)?;
        let candidate = client
            .get(current.clone())
            .timeout(ASSET_LINKS_TIMEOUT)
            .send()
            .await
            .map_err(|e| format!("failed to fetch {url}: {e}"))?;
        validate_asset_links_url(candidate.url())?;
        if candidate.status().is_redirection() {
            if hop == 4 {
                return Err("too many redirects fetching assetlinks.json".into());
            }
            let location = candidate
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "redirect missing Location header for assetlinks.json".to_owned())?;
            current = current
                .join(location)
                .map_err(|e| format!("invalid redirect target for assetlinks.json: {e}"))?;
            continue;
        }
        resp = Some(candidate);
        break;
    }
    let mut resp = resp.ok_or_else(|| "too many redirects fetching assetlinks.json".to_owned())?;
    if !resp.status().is_success() {
        return Err(format!("{url} returned HTTP {}", resp.status().as_u16()));
    }
    if resp
        .content_length()
        .is_some_and(|n| n > ASSET_LINKS_MAX_BYTES as u64)
    {
        return Err("assetlinks.json exceeds size limit".into());
    }
    // Read chunk by chunk so a body with no Content-Length is cut off at
    // the limit rather than buffered whole.
    let mut body = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("reading {url}: {e}"))?
    {
        append_within_limit(&mut body, &chunk, ASSET_LINKS_MAX_BYTES)?;
    }
    let Ok(json_str) = std::str::from_utf8(&body) else {
        return Err("assetlinks.json is not valid UTF-8".into());
    };
    Ok(json_str.to_owned())
}

fn validate_asset_links_url(url: &url::Url) -> std::result::Result<(), String> {
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || !is_safe_public_host(url.host_str())
    {
        return Err("assetlinks.json resolved to an untrusted origin".into());
    }
    Ok(())
}

/// Appends `chunk` to `body`, or fails without copying it when `body` would
/// grow past `limit` bytes.
fn append_within_limit(
    body: &mut Vec<u8>,
    chunk: &[u8],
    limit: usize,
) -> std::result::Result<(), String> {
    if body.len().saturating_add(chunk.len()) > limit {
        return Err("assetlinks.json exceeds 512 KiB limit".into());
    }
    body.extend_from_slice(chunk);
    Ok(())
}

type AssetLinksCacheKey = (String, String, Vec<String>, bool);

fn asset_links_cache() -> &'static Mutex<HashMap<AssetLinksCacheKey, (String, Instant)>> {
    static CACHE: OnceLock<Mutex<HashMap<AssetLinksCacheKey, (String, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_asset_links_lookup(key: &AssetLinksCacheKey) -> Option<String> {
    let mut guard = asset_links_cache().lock().ok()?;
    let now = Instant::now();
    guard.retain(|_, (_, exp)| *exp > now);
    guard.get(key).map(|(fp, _)| fp.clone())
}

fn cached_asset_links_insert(key: AssetLinksCacheKey, matched: String) {
    if let Ok(mut guard) = asset_links_cache().lock() {
        let now = Instant::now();
        guard.retain(|_, (_, exp)| *exp > now);
        if guard.len() >= ASSET_LINKS_CACHE_MAX
            && let Some(oldest) = guard.keys().next().cloned()
        {
            guard.remove(&oldest);
        }
        guard.insert(key, (matched, now + ASSET_LINKS_CACHE_TTL));
    }
}

fn is_safe_public_host(host: Option<&str>) -> bool {
    let Some(h) = host.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = h.trim_end_matches('.').to_ascii_lowercase();
    if lower == "localhost"
        || lower == "metadata"
        || lower == "metadata.google.internal"
        || [
            ".localhost",
            ".local",
            ".internal",
            ".lan",
            ".home",
            ".arpa",
            ".onion",
        ]
        .iter()
        .any(|suffix| lower.ends_with(suffix))
        || lower.parse::<IpAddr>().is_ok()
        || (lower.starts_with('[') && lower.ends_with(']'))
    {
        return false;
    }
    psl::domain(lower.as_bytes()).is_some_and(|domain| domain.suffix().is_known())
}

fn normalize_sha256_hex(raw: &str) -> Option<String> {
    let compact: String = raw
        .trim()
        .chars()
        .filter(|c| *c != ':')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (compact.len() == 64 && compact.bytes().all(|b| b.is_ascii_hexdigit())).then_some(compact)
}

fn decode_sha256_hex(raw: &str) -> Result<[u8; 32]> {
    let norm = normalize_sha256_hex(raw).ok_or_else(|| {
        DernError::new("expected a 64-character SHA-256 hex certificate fingerprint")
    })?;
    let mut out = [0u8; 32];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&norm[i * 2..i * 2 + 2], 16)
            .map_err(|e| DernError::new(format!("invalid hex fingerprint: {e}")))?;
    }
    Ok(out)
}

fn normalize_cert_list(certs: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(certs.len());
    for raw in certs {
        let norm = normalize_sha256_hex(raw)
            .ok_or_else(|| DernError::new("invalid APK signing certificate SHA-256 fingerprint"))?;
        if !out.contains(&norm) {
            out.push(norm);
        }
    }
    if out.is_empty() {
        return Err(DernError::new(
            "at least one APK signing certificate fingerprint is required",
        ));
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
struct AssetLinkStatement {
    #[serde(default)]
    relation: Vec<String>,
    target: Option<AssetLinkTarget>,
}

#[derive(Debug, Deserialize)]
struct AssetLinkTarget {
    #[serde(default)]
    namespace: String,
    #[serde(default)]
    package_name: String,
    #[serde(default)]
    sha256_cert_fingerprints: Vec<String>,
}

/// Verifies a `/.well-known/assetlinks.json` payload against a calling Android
/// `package_name` and its normalized `cert_sha256s` (`require_all_signers` when
/// `SigningInfo.hasMultipleSigners()` is true). Returns the matched normalized
/// SHA-256 fingerprint on authorization, or `None` if not authorized.
pub(crate) fn verify_asset_links_json(
    json_str: &str,
    package_name: &str,
    cert_sha256s: &[String],
    require_all_signers: bool,
) -> Result<Option<String>> {
    let normalized_caller = normalize_cert_list(cert_sha256s)?;
    let statements: Vec<AssetLinkStatement> = serde_json::from_str(json_str)
        .map_err(|e| DernError::new(format!("malformed assetlinks.json: {e}")))?;

    for stmt in statements {
        if !stmt.relation.iter().any(|rel| rel == ASSET_LINKS_RELATION) {
            continue;
        }
        let Some(target) = stmt.target else {
            continue;
        };
        if target.namespace != "android_app" || target.package_name != package_name {
            continue;
        }
        let allowed: Vec<String> = target
            .sha256_cert_fingerprints
            .iter()
            .filter_map(|fp| normalize_sha256_hex(fp))
            .collect();
        if allowed.is_empty() {
            continue;
        }
        if require_all_signers {
            if normalized_caller.iter().all(|c| allowed.contains(c)) {
                return Ok(Some(normalized_caller[0].clone()));
            }
        } else if let Some(found) = normalized_caller.iter().find(|c| allowed.contains(c)) {
            return Ok(Some(found.clone()));
        }
    }
    Ok(None)
}

/// A registration challenge as [`create_passkey_with`] decodes it, refused
/// when empty: a user-verification proof must vouch for some challenge.
pub(crate) fn decode_challenge_b64(challenge_b64: &str) -> Result<Vec<u8>> {
    let challenge = decode_b64_any(challenge_b64, "challenge_b64")?;
    if challenge.is_empty() {
        return Err(DernError::new(
            "user verification needs the challenge it vouches for",
        ));
    }
    Ok(challenge)
}

fn decode_b64_any(raw: &str, what: &'static str) -> Result<Vec<u8>> {
    let trimmed = raw.trim();
    if let Ok(bytes) = unb64(trimmed) {
        return Ok(bytes);
    }
    data_encoding::BASE64
        .decode(trimmed.as_bytes())
        .map_err(|e| DernError::new(format!("invalid base64 for {what}: {e}")))
}

async fn resolve_vault_arg<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    arg: &str,
    cached: bool,
) -> Result<VaultRef> {
    let trimmed = arg.trim();
    if trimmed.starts_with("at:space/") {
        return Ok(VaultRef::parse(trimmed)?);
    }
    let vaults = if cached {
        let known = engine.trust().known_vaults().await?;
        if known.is_empty() {
            engine.list_vaults().await?
        } else {
            known
        }
    } else {
        engine.list_vaults().await?
    };
    let mut matches = Vec::new();
    for v in vaults {
        let view = if cached {
            engine.read_vault(&v).await
        } else {
            engine.open_vault(&v).await
        };
        if let Ok(view) = view
            && view.name.eq_ignore_ascii_case(trimmed)
        {
            matches.push(v);
        }
    }
    match matches.len() {
        0 => Err(DernError::new(format!("vault {trimmed:?} not found"))),
        1 => Ok(matches.remove(0)),
        _ => Err(DernError::new(format!(
            "multiple vaults are named {trimmed:?}; pass the at:space/... reference"
        ))),
    }
}

fn summary_of(entry: &PasskeyEntry) -> PasskeySummary {
    PasskeySummary {
        vault: entry.vault.to_string(),
        vault_name: entry.vault_name.clone(),
        item_id: entry.item_id.clone(),
        item_name: entry.item_name.clone(),
        rp_id: entry.credential.rp_id.clone(),
        rp_name: entry.credential.rp_name.clone(),
        credential_id_b64: entry.credential.credential_id_b64(),
        user_handle_b64: b64(entry.credential.user_handle.as_slice()),
        user_name: entry.credential.user_name.clone(),
        user_display_name: entry.credential.user_display_name.clone(),
        algorithm: entry.credential.algorithm.cose_id(),
        sign_count: entry.credential.sign_count,
        attached: entry.attached,
        needs_rotation: entry.needs_rotation,
        created_at: entry.credential.created_at,
        updated_at: entry.credential.updated_at,
    }
}

pub(crate) async fn create_passkey_with<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    params: PasskeyCreateParams,
) -> Result<PasskeyCreatedResult> {
    let vault = resolve_vault_arg(engine, &params.vault, false).await?;
    let user_handle = Bytes(decode_b64_any(&params.user_handle_b64, "user_handle_b64")?);
    let challenge = Bytes(decode_b64_any(&params.challenge_b64, "challenge_b64")?);
    let mut exclude = Vec::with_capacity(params.exclude_credentials_b64.len());
    for c in &params.exclude_credentials_b64 {
        exclude.push(Bytes(decode_b64_any(c, "exclude_credentials_b64")?));
    }

    let mut req = PasskeyCreateRequest::new(
        params.rp_id,
        params.origin,
        user_handle,
        params.user_name,
        challenge,
    );
    req.rp_name = params.rp_name;
    req.user_display_name = params.user_display_name;
    req.user_verified = params.user_verified;
    if params.pub_key_cred_params.is_empty() {
        req.pub_key_cred_params = DEFAULT_PUB_KEY_CRED_PARAMS.to_vec();
    } else {
        req.pub_key_cred_params = params.pub_key_cred_params;
    }
    req.exclude_credentials = exclude;

    let (rec, resp) = engine
        .create_passkey(
            &vault,
            &req,
            params.item_name.as_deref(),
            params.attach_to_login.as_deref(),
        )
        .await?;
    let view = engine.read_vault(&vault).await?;
    let item_name = view.item_by_id(&rec.item_id).map_or_else(
        |_| resp.credential.default_item_name(),
        |i| i.plaintext.name.clone(),
    );

    Ok(PasskeyCreatedResult {
        vault: vault.to_string(),
        item_id: rec.item_id,
        item_name,
        rp_id: resp.credential.rp_id.clone(),
        credential_id_b64: b64(resp.credential_id.as_slice()),
        attestation_object_b64: b64(resp.attestation_object.as_slice()),
        authenticator_data_b64: b64(resp.authenticator_data.as_slice()),
        client_data_json_b64: b64(resp.client_data_json.as_bytes()),
        client_data_json: resp.client_data_json.clone(),
        public_key_cose_b64: b64(resp.public_key_cose.as_slice()),
        public_key_spki_b64: b64(resp.public_key_spki.as_slice()),
        algorithm: resp.algorithm,
        authenticator_attachment: resp.authenticator_attachment.clone(),
        transports: resp.transports.clone(),
    })
}

pub(crate) async fn list_passkeys_with<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vault: Option<&str>,
    rp_id: Option<&str>,
) -> Result<Vec<PasskeySummary>> {
    let vref = match vault {
        Some(v) => Some(resolve_vault_arg(engine, v, true).await?),
        None => None,
    };
    let mut entries = engine.list_passkeys(vref.as_ref(), true).await?;
    if let Some(rp) = rp_id.map(str::trim).filter(|s| !s.is_empty()) {
        entries.retain(|e| e.credential.rp_id.eq_ignore_ascii_case(rp));
    }
    Ok(entries.iter().map(summary_of).collect())
}

pub(crate) async fn assert_passkey_with<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    params: PasskeyAssertionParams,
    cached: bool,
) -> Result<PasskeyAssertionResult> {
    let vref = match params.vault.as_deref() {
        Some(v) => Some(resolve_vault_arg(engine, v, cached).await?),
        None => None,
    };
    let client_data_hash = match params.client_data_hash_b64.as_deref() {
        Some(raw) => {
            let bytes = decode_b64_any(raw, "client_data_hash_b64")?;
            let arr: [u8; 32] = bytes.try_into().map_err(|_| {
                DernError::new("client_data_hash_b64 must decode to exactly 32 bytes")
            })?;
            Some(arr)
        }
        None => None,
    };
    let challenge = if params.challenge_b64.trim().is_empty() && client_data_hash.is_some() {
        Bytes(Vec::new())
    } else {
        Bytes(decode_b64_any(&params.challenge_b64, "challenge_b64")?)
    };
    let mut allow = Vec::with_capacity(params.allow_credentials_b64.len());
    for c in &params.allow_credentials_b64 {
        allow.push(Bytes(decode_b64_any(c, "allow_credentials_b64")?));
    }

    let mut req = PasskeyGetRequest::new(params.rp_id, params.origin, challenge);
    req.allow_credentials = allow;
    req.client_data_hash = client_data_hash;
    req.user_verified = params.user_verified;

    let (entry, resp) = if cached {
        engine
            .get_passkey_assertion_cached(vref.as_ref(), &req, params.item_name_or_id.as_deref())
            .await?
    } else {
        engine
            .get_passkey_assertion(vref.as_ref(), &req, params.item_name_or_id.as_deref(), true)
            .await?
    };

    Ok(PasskeyAssertionResult {
        vault: entry.vault.to_string(),
        item_id: entry.item_id.clone(),
        item_name: entry.item_name.clone(),
        rp_id: resp.rp_id,
        credential_id_b64: b64(resp.credential_id.as_slice()),
        user_handle_b64: b64(resp.user_handle.as_slice()),
        authenticator_data_b64: b64(resp.authenticator_data.as_slice()),
        client_data_json_b64: b64(resp.client_data_json.as_bytes()),
        client_data_json: resp.client_data_json,
        client_data_hash_b64: b64(&resp.client_data_hash),
        signature_b64: b64(resp.signature.as_slice()),
        sign_count: entry.credential.sign_count,
        authenticator_attachment: resp.authenticator_attachment,
    })
}

pub(crate) async fn export_passkeys_cxf_with<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vault: Option<&str>,
    cached: bool,
    auth: &ExportAuthorization,
) -> Result<Zeroizing<String>> {
    let vref = match vault {
        Some(v) => Some(resolve_vault_arg(engine, v, cached).await?),
        None => None,
    };
    let exported = engine
        .export_passkeys_cxf_mode_authorized(vref.as_ref(), cached, auth)
        .await?;
    Ok(exported)
}

pub(crate) async fn import_passkeys_cxf_with<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    vault: &str,
    cxf_json: &str,
) -> Result<Vec<PasskeySummary>> {
    let vref = resolve_vault_arg(engine, vault, false).await?;
    let records = engine.import_passkeys_cxf(&vref, cxf_json).await?;
    let wanted: std::collections::BTreeSet<&str> =
        records.iter().map(|r| r.item_id.as_str()).collect();
    let entries = engine.list_passkeys(Some(&vref), false).await?;
    Ok(entries
        .iter()
        .filter(|e| wanted.contains(e.item_id.as_str()))
        .map(summary_of)
        .collect())
}

#[cfg(test)]
mod tests {
    use dern_core::crypto::VerifyingKey;
    use dern_core::device::{DeviceEvent, DeviceState};
    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::fsm::StateMachine as _;
    use dern_core::item::ItemType;
    use dern_core::keys::{DeviceKind, LocalIdentity};
    use dern_core::nsid;
    use dern_core::passkey::{PasskeyCreateRequest, verify_assertion, verify_assertion_response};
    use dern_core::ports::SystemClock;
    use dern_core::ports::memory::MemoryNetwork;
    use dern_core::vault::VaultRef;
    use dern_store::{AccountProfile, OAuthSession, SessionConfig};

    use super::*;
    use crate::{PLC, Protection};

    #[test]
    fn the_privileged_allowlist_json_carries_the_rust_table() {
        let json: serde_json::Value =
            serde_json::from_str(&privileged_browser_allowlist_json()).unwrap();
        let apps = json["apps"].as_array().unwrap();
        assert_eq!(apps.len(), dern_session::browsers::TRUSTED_BROWSERS.len());
        let chrome = apps
            .iter()
            .find(|a| a["info"]["package_name"] == "com.android.chrome")
            .unwrap();
        assert_eq!(chrome["type"], "android");
        let signatures = chrome["info"]["signatures"].as_array().unwrap();
        assert_eq!(
            signatures[0]["cert_fingerprint_sha256"],
            "F0:FD:6C:5B:41:0F:25:CB:25:C3:B5:33:46:C8:97:2F:AE:30:F8:EE:74:11:DF:91:04:80:AD:6B:2D:60:DB:83"
        );
        assert_eq!(signatures[0]["build"], "release");
        assert_eq!(signatures[1]["build"], "userdebug");
        assert_eq!(trusted_browsers_version(), 1);
    }

    #[tokio::test]
    async fn in_app_and_apple_callers_get_the_relying_party_origin() {
        assert_eq!(
            caller_origin("example.com", CallerInfo::InApp)
                .await
                .unwrap(),
            "https://example.com"
        );
        assert_eq!(
            caller_origin("example.com", CallerInfo::ApplePlatform)
                .await
                .unwrap(),
            "ios:webcredentials:example.com"
        );
        assert!(caller_origin("co.uk", CallerInfo::InApp).await.is_err());
        // An app with no certificate cannot be checked against asset links.
        assert!(
            caller_origin(
                "example.com",
                CallerInfo::AndroidApp {
                    package: "com.example".into(),
                    cert_sha256s: vec![],
                    multiple_signers: false,
                }
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // end-to-end create, attach, assert, and CXF round-trip
    async fn mobile_passkey_create_list_assert_and_cxf_round_trip() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            dern_core::ports::memory::MemoryTrust::default(),
            SystemClock,
            "phone",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();

        let created = create_passkey_with(
            &engine,
            PasskeyCreateParams {
                vault: "Personal".into(),
                rp_id: "github.com".into(),
                rp_name: Some("GitHub".into()),
                origin: "https://github.com".into(),
                user_handle_b64: b64(b"user-123"),
                user_name: "alice@example.com".into(),
                user_display_name: Some("Alice".into()),
                challenge_b64: b64(b"challenge-bytes-16-plus!"),
                pub_key_cred_params: vec![-7],
                exclude_credentials_b64: vec![],
                item_name: Some("GitHub Passkey".into()),
                attach_to_login: None,
                user_verified: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(created.rp_id, "github.com");
        assert_eq!(created.algorithm, -7);
        let created_auth = unb64(&created.authenticator_data_b64).unwrap();
        assert_ne!(created_auth[32] & 0x04, 0, "UV=1 must be set");

        // Attach a passkey onto an existing #Login item too.
        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "Acme Login".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: std::collections::BTreeMap::from([(
                        "password".into(),
                        "pw-acme".into(),
                    )]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        let android_origin = format!("android:apk-key-hash:{}", b64(&[0x42; 32]));
        let attached = create_passkey_with(
            &engine,
            PasskeyCreateParams {
                vault: personal.to_string(),
                rp_id: "acme.example".into(),
                rp_name: None,
                origin: android_origin.clone(),
                user_handle_b64: b64(b"acme-user"),
                user_name: "alice@acme.example".into(),
                user_display_name: None,
                challenge_b64: b64(b"android-challenge-bytes!"),
                pub_key_cred_params: vec![-8],
                exclude_credentials_b64: vec![],
                item_name: None,
                attach_to_login: Some("Acme Login".into()),
                user_verified: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(attached.algorithm, -8);

        let listed = list_passkeys_with(&engine, None, None).await.unwrap();
        assert_eq!(listed.len(), 2);
        let gh_list = list_passkeys_with(&engine, None, Some("github.com"))
            .await
            .unwrap();
        assert_eq!(gh_list.len(), 1);
        assert!(!gh_list[0].attached);

        let challenge = b"get-challenge-32-bytes-minimum!!";
        let assertion = assert_passkey_with(
            &engine,
            PasskeyAssertionParams {
                vault: None,
                rp_id: "acme.example".into(),
                origin: android_origin.clone(),
                challenge_b64: b64(challenge),
                allow_credentials_b64: vec![attached.credential_id_b64.clone()],
                client_data_hash_b64: None,
                item_name_or_id: None,
                user_verified: true,
            },
            false,
        )
        .await
        .unwrap();
        assert_eq!(assertion.sign_count, 1);

        let cose_bytes = unb64(&attached.public_key_cose_b64).unwrap();
        let auth_data = unb64(&assertion.authenticator_data_b64).unwrap();
        assert_ne!(auth_data[32] & 0x04, 0, "UV=1 must be set on assertion");
        let cd_hash: [u8; 32] = unb64(&assertion.client_data_hash_b64)
            .unwrap()
            .try_into()
            .unwrap();
        let sig = unb64(&assertion.signature_b64).unwrap();
        verify_assertion(&cose_bytes, "acme.example", &auth_data, &cd_hash, &sig).unwrap();

        // When user_verified is false, UV bit must remain 0.
        let unverified = assert_passkey_with(
            &engine,
            PasskeyAssertionParams {
                vault: None,
                rp_id: "acme.example".into(),
                origin: android_origin,
                challenge_b64: b64(challenge),
                allow_credentials_b64: vec![attached.credential_id_b64.clone()],
                client_data_hash_b64: None,
                item_name_or_id: None,
                user_verified: false,
            },
            false,
        )
        .await
        .unwrap();
        let unverified_auth = unb64(&unverified.authenticator_data_b64).unwrap();
        assert_eq!(unverified_auth[32] & 0x04, 0, "UV=0 when unverified");

        // CXF export -> import into a second vault.
        let now = dern_core::ports::SystemClock.now();
        let auth = ExportAuthorization::new(ExportFormat::FidoCxf, true, now, now).unwrap();
        let cxf = export_passkeys_cxf_with(&engine, Some("Personal"), false, &auth)
            .await
            .unwrap();
        let second = engine
            .create_vault("Imported", dern_core::ports::SpacePolicy::Members, None)
            .await
            .unwrap();
        let imported = import_passkeys_cxf_with(&engine, second.as_str(), &cxf)
            .await
            .unwrap();
        assert_eq!(imported.len(), 2);
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // offline DernClient keyring + Turso snapshot passkey flow
    async fn dern_client_lists_and_asserts_cached_passkey_offline() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let did = "did:plc:alicepasskeyaaaaaaaaaaaa";
        let vault_ref = VaultRef::parse(&format!(
            "at:space/{did}/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();

        // Populate a valid signed VaultSnapshot in MemoryNetwork, then mirror it into DernClient's TursoTrustStore.
        let mem = MemoryNetwork::new();
        let mem_client = mem.client(did, "alice.test");
        let (mem_engine, _) = Engine::test_account(
            mem_client,
            dern_core::ports::memory::MemoryTrust::default(),
            SystemClock,
            "phone",
        )
        .await
        .unwrap();
        let device = mem_engine.identity().device.clone();
        let create_req = PasskeyCreateRequest::new(
            "example.com",
            "https://example.com",
            Bytes(b"uid-1".to_vec()),
            "alice@example.com",
            Bytes(b"create-challenge-16b".to_vec()),
        );
        let (_, created) = mem_engine
            .create_passkey(&vault_ref, &create_req, Some("Example Passkey"), None)
            .await
            .unwrap();
        let _ = mem_engine.open_vault(&vault_ref).await.unwrap();
        let snapshot = mem_engine
            .trust()
            .cached_snapshot(&vault_ref)
            .await
            .unwrap()
            .unwrap();
        let acct_records = mem_engine
            .trust()
            .cached_account(did)
            .await
            .unwrap()
            .unwrap();
        let root = acct_records.root.clone().unwrap();

        let protection = Protection::Passphrase {
            passphrase: "pass".into(),
        };
        let mut contents = client.keyring(&protection).unwrap().load().unwrap();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.into(),
                device: device.id(),
            })
            .unwrap()
            .0;
        let identity = LocalIdentity {
            did: did.into(),
            device,
            kind: DeviceKind::Full,
            name: "phone".into(),
            account: None,
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: PLC.into(),
            oauth: Some(OAuthSession {
                did: did.into(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "rt".into(),
                access_token: None,
                expires_at: None,
            }),
        };
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did,
                Some(identity),
                state,
                Some(session),
            ))
            .unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            store
                .pin_root(did, &VerifyingKey::from_bytes(&root.root_key).unwrap())
                .await
                .unwrap();
            store
                .commit_identity(did, &mem.identity_commit(did))
                .await
                .unwrap();
            store.cache_snapshot(&snapshot).await.unwrap();
            store.remember_vault(&vault_ref).await.unwrap();
        }
        client
            .keyring(&protection)
            .unwrap()
            .save(&contents)
            .unwrap();
        client.unlock(protection).await.unwrap();

        let list = client.list_passkeys(None, None).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].rp_id, "example.com");
        assert_eq!(list[0].item_name, "Example Passkey");

        let challenge = b"ios-or-android-challenge-bytes";
        let assertion = client
            .assert_passkey(PasskeyAssertionParams {
                vault: None,
                rp_id: "example.com".into(),
                origin: "https://login.example.com".into(),
                challenge_b64: b64(challenge),
                allow_credentials_b64: vec![list[0].credential_id_b64.clone()],
                client_data_hash_b64: None,
                item_name_or_id: None,
                user_verified: true,
            })
            .await
            .unwrap();
        assert_eq!(assertion.credential_id_b64, list[0].credential_id_b64);

        let resp = dern_core::passkey::PasskeyAssertionResponse {
            credential_id: Bytes(unb64(&assertion.credential_id_b64).unwrap()),
            rp_id: assertion.rp_id.clone(),
            user_handle: Bytes(unb64(&assertion.user_handle_b64).unwrap()),
            authenticator_data: Bytes(unb64(&assertion.authenticator_data_b64).unwrap()),
            client_data_json: assertion.client_data_json.clone(),
            client_data_hash: unb64(&assertion.client_data_hash_b64)
                .unwrap()
                .try_into()
                .unwrap(),
            signature: Bytes(unb64(&assertion.signature_b64).unwrap()),
            authenticator_attachment: assertion.authenticator_attachment.clone(),
        };
        verify_assertion_response(
            created.public_key_cose.as_slice(),
            "example.com",
            "https://login.example.com",
            challenge,
            &resp,
        )
        .unwrap();

        // The item detail never carries the raw private key: only the
        // re-authenticated CXF export below hands it out.
        let detail = client
            .item(vault_ref.to_string(), "Example Passkey".into())
            .await
            .unwrap();
        assert_eq!(detail.kind, "#Passkey");
        assert!(detail.fields.iter().any(|f| f.key == "credentialId"));
        assert!(detail.fields.iter().all(|f| f.key != "privateKey"));

        // Wrong passphrase, wrong device key, and unacknowledged risk must all fail cleanly.
        assert!(
            client
                .export_passkeys_cxf(
                    Some(vault_ref.to_string()),
                    Protection::Passphrase {
                        passphrase: "wrong".into(),
                    },
                    true,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_passkeys_cxf(
                    Some(vault_ref.to_string()),
                    Protection::DeviceKey { key: vec![4; 32] },
                    true,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_passkeys_cxf(
                    Some(vault_ref.to_string()),
                    Protection::Passphrase {
                        passphrase: "pass".into(),
                    },
                    false,
                )
                .await
                .is_err()
        );

        let cxf = client
            .export_passkeys_cxf(
                Some(vault_ref.to_string()),
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                true,
            )
            .await
            .unwrap();
        let parsed = dern_core::passkey::import_cxf(&cxf).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].credential_id, created.credential_id);

        // DeviceKey-sealed keyring also enforces DeviceKey re-authentication for CXF export.
        let device_key = Protection::DeviceKey { key: vec![9; 32] };
        client
            .change_protection(
                Protection::Passphrase {
                    passphrase: "pass".into(),
                },
                device_key.clone(),
            )
            .await
            .unwrap();
        assert!(
            client
                .export_passkeys_cxf(
                    Some(vault_ref.to_string()),
                    Protection::DeviceKey { key: vec![1; 32] },
                    true,
                )
                .await
                .is_err()
        );
        assert!(
            client
                .export_passkeys_cxf(Some(vault_ref.to_string()), device_key.clone(), false)
                .await
                .is_err()
        );
        let cxf_dk = client
            .export_passkeys_cxf(Some(vault_ref.to_string()), device_key, true)
            .await
            .unwrap();
        assert_eq!(dern_core::passkey::import_cxf(&cxf_dk).unwrap().len(), 1);
    }

    #[test]
    fn asset_links_verification_enforces_relation_package_and_cert_rotation() {
        let cert_old = "14:6D:E9:83:C5:73:06:50:D8:EE:B9:95:2F:34:FC:64:16:A0:83:42:E6:1D:BE:A8:8A:04:96:B2:3F:CF:44:E5";
        let cert_new = "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83";
        let cert_evil = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

        let json = format!(
            r#"[
                {{
                    "relation": ["delegate_permission/common.handle_all_urls"],
                    "target": {{
                        "namespace": "android_app",
                        "package_name": "com.example.evil",
                        "sha256_cert_fingerprints": ["{cert_evil}"]
                    }}
                }},
                {{
                    "relation": ["delegate_permission/common.handle_all_urls", "delegate_permission/common.get_login_creds"],
                    "target": {{
                        "namespace": "android_app",
                        "package_name": "com.example.bank",
                        "sha256_cert_fingerprints": ["{cert_old}"]
                    }}
                }}
            ]"#
        );

        // Matches active or rotated certificate history.
        let matched = verify_asset_links_json(
            &json,
            "com.example.bank",
            &[cert_new.into(), cert_old.into()],
            false,
        )
        .unwrap();
        assert_eq!(matched, Some(normalize_sha256_hex(cert_old).unwrap()));

        // Multi-signer requires ALL signers to match.
        assert_eq!(
            verify_asset_links_json(
                &json,
                "com.example.bank",
                &[cert_new.into(), cert_old.into()],
                true,
            )
            .unwrap(),
            None
        );

        // Missing common.get_login_creds relation fails closed even when package + cert match.
        assert_eq!(
            verify_asset_links_json(&json, "com.example.evil", &[cert_evil.into()], false).unwrap(),
            None
        );

        // Wrong package fails closed.
        assert_eq!(
            verify_asset_links_json(&json, "com.other.app", &[cert_old.into()], false).unwrap(),
            None
        );

        // Malformed JSON fails with error.
        assert!(
            verify_asset_links_json("{not json", "com.example.bank", &[cert_old.into()], false)
                .is_err()
        );

        // Canonical android:apk-key-hash origin uses unpadded base64url.
        let origin = android_apk_key_hash_origin(cert_new.into()).unwrap();
        assert!(origin.starts_with("android:apk-key-hash:"));
        assert!(!origin.contains('='));
        dern_core::passkey::validate_rp_and_origin("example.com", &origin).unwrap();
    }

    #[test]
    fn asset_links_body_stops_at_the_limit_while_streaming() {
        let mut body = Vec::new();
        let chunk = vec![b'x'; 200 * 1024];
        append_within_limit(&mut body, &chunk, ASSET_LINKS_MAX_BYTES).unwrap();
        append_within_limit(&mut body, &chunk, ASSET_LINKS_MAX_BYTES).unwrap();
        assert!(append_within_limit(&mut body, &chunk, ASSET_LINKS_MAX_BYTES).is_err());
        // The rejected chunk is never buffered.
        assert_eq!(body.len(), 400 * 1024);
        // A body of exactly the limit is accepted.
        let mut exact = Vec::new();
        let full = vec![b'x'; ASSET_LINKS_MAX_BYTES];
        append_within_limit(&mut exact, &full, ASSET_LINKS_MAX_BYTES).unwrap();
        assert!(append_within_limit(&mut exact, b"x", ASSET_LINKS_MAX_BYTES).is_err());
    }

    #[test]
    fn asset_links_rejects_local_internal_metadata_and_userinfo_urls() {
        for bad in [
            "localhost",
            "app.localhost",
            "printer.local",
            "metadata.google.internal",
            "service.internal",
            "router.lan",
            "nas.home",
            "10.0.0.1.in-addr.arpa",
            "example.onion",
            "127.0.0.1",
            "169.254.169.254",
            "[::1]",
            "corp.intranet",
        ] {
            assert!(!is_safe_public_host(Some(bad)), "should reject {bad}");
        }
        assert!(is_safe_public_host(Some("example.com")));
        assert!(is_safe_public_host(Some("login.example.co.uk")));
        assert!(
            validate_asset_links_url(
                &url::Url::parse("https://user:pass@example.com/.well-known/assetlinks.json")
                    .unwrap()
            )
            .is_err()
        );
        assert!(
            validate_asset_links_url(
                &url::Url::parse("http://example.com/.well-known/assetlinks.json").unwrap()
            )
            .is_err()
        );
        assert!(
            validate_asset_links_url(
                &url::Url::parse("https://example.com/.well-known/assetlinks.json").unwrap()
            )
            .is_ok()
        );
    }
}
