//! Re-authentication tickets with verifiable presence (WP-C4).
//!
//! An operation that exports secrets, changes the keyring's protection,
//! purges the account, adds a device, grants ownership, pins an account,
//! loosens the session policy or deletes a passkey takes a
//! [`ReauthTicket`] in its `_with_reauth` variant. The app asks for a
//! challenge with [`DernClient::begin_reauth`], proves the user is present
//! and turns the challenge into a ticket with
//! [`DernClient::complete_reauth`]. The proof is either the passphrase,
//! counted by the wrong-secret limiter, or a new signature over
//! [`ReauthChallenge::signed_message`] by the device's enrolled presence
//! key, an auth-bound hardware key the platform releases only after a fresh
//! biometric or device-credential check. A device key the app already
//! holds is not a proof: nothing about it shows that the user is there now.
//!
//! Rust keeps the challenges and tickets in memory: a ticket is good once,
//! for its scope and the account that was active when it was issued, for
//! 60 seconds on the boot clock, and never after a lock
//! (`dern_session::reauth`).

use dern_session::presence::{self, PresenceKey};
use dern_session::reauth::{self, Ticket, TicketRefusal};
use dern_session::{Clock as _, Moment};
use dern_store::Keyring;
use rand::RngCore as _;
use rand::rngs::OsRng;
use zeroize::Zeroizing;

use std::sync::Arc;

use crate::{
    DernClient, DernError, MobileEngine, Protection, Result, UnlockOrigin, has_identity_for, locked,
};

/// What a re-authentication allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ReauthScope {
    /// A plaintext, CXF or backup export.
    Export,
    /// Changing how the keyring is protected.
    ChangeProtection,
    /// Purging the account's PDS data.
    Purge,
    /// Adding a device.
    AddDevice,
    /// Granting the owner role.
    GrantOwner,
    /// Pinning an account's trust anchor.
    ConfirmAccount,
    /// Loosening the session policy.
    LoosenPolicy,
    /// Deleting a passkey.
    DeletePasskey,
    /// Revoking a device.
    RevokeDevice,
    /// Trusting an app to name the website it shows.
    TrustApp,
}

impl From<ReauthScope> for reauth::ReauthScope {
    fn from(scope: ReauthScope) -> Self {
        match scope {
            ReauthScope::Export => Self::Export,
            ReauthScope::ChangeProtection => Self::ChangeProtection,
            ReauthScope::Purge => Self::Purge,
            ReauthScope::AddDevice => Self::AddDevice,
            ReauthScope::GrantOwner => Self::GrantOwner,
            ReauthScope::ConfirmAccount => Self::ConfirmAccount,
            ReauthScope::LoosenPolicy => Self::LoosenPolicy,
            ReauthScope::DeletePasskey => Self::DeletePasskey,
            ReauthScope::RevokeDevice => Self::RevokeDevice,
            ReauthScope::TrustApp => Self::TrustApp,
        }
    }
}

impl From<reauth::ReauthScope> for ReauthScope {
    fn from(scope: reauth::ReauthScope) -> Self {
        use reauth::ReauthScope as Scope;
        match scope {
            Scope::Export => Self::Export,
            Scope::ChangeProtection => Self::ChangeProtection,
            Scope::Purge => Self::Purge,
            Scope::AddDevice => Self::AddDevice,
            Scope::GrantOwner => Self::GrantOwner,
            Scope::ConfirmAccount => Self::ConfirmAccount,
            Scope::LoosenPolicy => Self::LoosenPolicy,
            Scope::DeletePasskey => Self::DeletePasskey,
            Scope::RevokeDevice => Self::RevokeDevice,
            Scope::TrustApp => Self::TrustApp,
        }
    }
}

/// A request for proof that the user is present.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReauthChallenge {
    /// The challenge's 32-byte nonce, passed back to
    /// [`DernClient::complete_reauth`].
    pub nonce: Vec<u8>,
    /// What the ticket will allow.
    pub scope: ReauthScope,
    /// The account it is for: the active account when it was issued.
    pub did: String,
    /// The exact bytes a presence key signs:
    /// `"dern-reauth-v1" || nonce || len(scope) || scope || did`, with a
    /// one-byte scope length. Sign these, never a message built in the app.
    pub signed_message: Vec<u8>,
    /// Whether the user acknowledged the export's risk before it was
    /// issued. A plaintext or CXF export needs it.
    pub acknowledged_risk: bool,
    /// How long the challenge, and the ticket it becomes, lasts, in
    /// seconds from when it was issued.
    pub expires_in_secs: u64,
}

/// How the user proves they are present.
#[derive(Clone, uniffi::Enum)]
pub enum ReauthProof {
    /// The keyring's passphrase. Counts against the wrong-secret limit.
    Passphrase {
        /// The passphrase.
        passphrase: String,
    },
    /// A signature over [`ReauthChallenge::signed_message`] by the enrolled
    /// presence key: P-256 ECDSA with SHA-256, DER or 64-byte `r || s`.
    PresenceSignature {
        /// The signature.
        signature: Vec<u8>,
    },
}

impl zeroize::Zeroize for ReauthProof {
    fn zeroize(&mut self) {
        match self {
            Self::Passphrase { passphrase } => passphrase.zeroize(),
            Self::PresenceSignature { signature } => signature.zeroize(),
        }
    }
}

/// A single-use permission for one scope and one account, for 60 seconds
/// and until the next lock.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReauthTicket {
    /// The opaque value Rust redeems.
    pub id: Vec<u8>,
    /// What it allows.
    pub scope: ReauthScope,
}

impl std::fmt::Debug for ReauthTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReauthTicket")
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

fn refusal(refusal: TicketRefusal) -> DernError {
    DernError::new(refusal.to_string())
}

fn presence_error(error: presence::PresenceError) -> DernError {
    DernError::new(error.to_string())
}

fn random_32() -> [u8; 32] {
    let mut bytes = [0; 32];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn nonce_of(nonce: &[u8]) -> Result<[u8; 32]> {
    nonce
        .try_into()
        .map_err(|_| refusal(TicketRefusal::Unknown))
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Issues a challenge for `scope` on the active account. Needs the app
    /// unlocked. For a plaintext or CXF export, show the risk warning first
    /// and pass `acknowledged_risk = true`: the acknowledgement belongs to
    /// the ticket and cannot be added later. Only [`ReauthScope::Export`]
    /// takes one.
    #[uniffi::method(default(acknowledged_risk = false))]
    pub async fn begin_reauth(
        &self,
        scope: ReauthScope,
        acknowledged_risk: bool,
    ) -> Result<ReauthChallenge> {
        if acknowledged_risk && scope != ReauthScope::Export {
            return Err(DernError::new(
                "only an export takes a risk acknowledgement",
            ));
        }
        let did = self.engine().await?.identity().did.clone();
        let now = self.reauth_now();
        let nonce = random_32();
        let challenge = {
            let mut tickets = self.reauth_tickets();
            if acknowledged_risk {
                tickets.begin_acknowledged(&self.lock_generation, &did, nonce, now)
            } else {
                tickets.begin(&self.lock_generation, scope.into(), &did, nonce, now)
            }
        };
        Ok(ReauthChallenge {
            nonce: challenge.nonce().to_vec(),
            scope,
            did,
            signed_message: challenge.signed_message(),
            acknowledged_risk: challenge.acknowledged_risk(),
            expires_in_secs: reauth::TICKET_TTL_SECS,
        })
    }

    /// Answers the challenge `nonce` with `proof` and returns the ticket.
    /// A passphrase must open the keyring and counts against the
    /// wrong-secret limit; a presence signature must verify over the
    /// challenge's signed message with the enrolled presence key. A failed
    /// proof spends the challenge: begin again.
    pub async fn complete_reauth(
        &self,
        nonce: Vec<u8>,
        proof: ReauthProof,
    ) -> Result<ReauthTicket> {
        let proof = Zeroizing::new(proof);
        let nonce = nonce_of(&nonce)?;
        let challenge = self
            .reauth_tickets()
            .challenge(&nonce)
            .ok_or_else(|| refusal(TicketRefusal::Unknown))?;
        let verified = match &*proof {
            ReauthProof::Passphrase { passphrase } => {
                let protection = Zeroizing::new(Protection::Passphrase {
                    passphrase: passphrase.clone(),
                });
                self.reauthenticate(&protection).await.map(drop)
            }
            ReauthProof::PresenceSignature { signature } => {
                self.verify_presence(&challenge.signed_message(), signature)
                    .await
            }
        };
        if let Err(error) = verified {
            self.reauth_tickets().cancel(&nonce);
            return Err(error);
        }
        let did = match self.engine().await {
            Ok(engine) => engine.identity().did.clone(),
            Err(error) => {
                self.reauth_tickets().cancel(&nonce);
                return Err(error);
            }
        };
        let now = self.reauth_now();
        let ticket = self
            .reauth_tickets()
            .complete(
                &self.lock_generation,
                &nonce,
                challenge.scope(),
                &did,
                random_32(),
                now,
            )
            .map_err(refusal)?;
        Ok(ReauthTicket {
            id: ticket.id().to_vec(),
            scope: challenge.scope().into(),
        })
    }

    /// Seals `public_key`, the public half of this device's presence key
    /// (an X.509 `SubjectPublicKeyInfo` or a SEC1 point), in the keyring,
    /// replacing any earlier one. Needs the app unlocked and the `current`
    /// passphrase or device key, which must open the keyring (and counts
    /// against the wrong-secret limit when it is a passphrase), so being
    /// unlocked alone never lets anyone enrol a key. Call it at set-up, and
    /// whenever the platform invalidated the old key.
    pub async fn enrol_presence_key(&self, current: Protection, public_key: Vec<u8>) -> Result<()> {
        let current = Zeroizing::new(current);
        let key = PresenceKey::from_bytes(&public_key).map_err(presence_error)?;
        self.seal_presence_key(&current, key.to_sec1_bytes()).await
    }

    /// Unlocks like [`DernClient::unlock_from`] and, with the same secret,
    /// seals `public_key` as this device's presence key when the keyring
    /// holds no key or another one. This is how a keyring sealed before
    /// presence keys existed enrols one, on its first unlock after the
    /// upgrade. A malformed key is refused before anything is opened; if
    /// sealing the key fails after the unlock, the client locks again and
    /// the call fails.
    pub async fn unlock_enrolling_presence_key(
        &self,
        protection: Protection,
        origin: UnlockOrigin,
        public_key: Vec<u8>,
    ) -> Result<crate::AccountInfo> {
        let key = PresenceKey::from_bytes(&public_key).map_err(presence_error)?;
        let enrol_with = Zeroizing::new(protection.clone());
        let info = self.unlock_with_origin(protection, origin).await?;
        if let Err(error) = self
            .seal_presence_key(&enrol_with, key.to_sec1_bytes())
            .await
        {
            self.lock().await;
            return Err(error);
        }
        Ok(info)
    }

    /// Whether the keyring holds a presence key. Needs the app unlocked.
    pub async fn presence_key_enrolled(&self) -> Result<bool> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(unlocked.contents.presence_public_key.is_some())
    }

    /// Whether the keyring's presence key is `public_key` (an X.509
    /// `SubjectPublicKeyInfo` or a SEC1 point). `false` when it holds no
    /// key or another one: the platform made a new key that was never
    /// enrolled, and its signatures would be refused until it is. A
    /// malformed key is refused. Needs the app unlocked.
    #[allow(clippy::needless_pass_by_value)] // UniFFI passes Vec arguments by value.
    pub async fn presence_key_enrolled_is(&self, public_key: Vec<u8>) -> Result<bool> {
        let key = PresenceKey::from_bytes(&public_key).map_err(presence_error)?;
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(
            unlocked.contents.presence_public_key.as_deref()
                == Some(key.to_sec1_bytes().as_slice()),
        )
    }
}

impl DernClient {
    /// Refuses a legacy non-reauthenticated call once the client owns a
    /// session or holds an enrolled presence key, so native callers must
    /// go through the matching `*_with_reauth` entry point.
    pub(crate) async fn refuse_without_reauth(&self, action: &str) -> Result<()> {
        if self.session.is_some() || self.presence_key_enrolled().await? {
            return Err(DernError::new(format!(
                "{action} requires re-authentication"
            )));
        }
        Ok(())
    }

    /// The challenges and tickets of this session.
    pub(crate) fn reauth_tickets(&self) -> std::sync::MutexGuard<'_, reauth::Tickets> {
        // Holds no secret, and every operation leaves it consistent.
        self.reauth_tickets
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Now on the session's clock, or the system's for a legacy client.
    fn reauth_now(&self) -> Moment {
        self.session
            .as_ref()
            .map_or_else(|| dern_session::SystemClock.now(), |session| session.now())
    }

    /// Spends `ticket` on `scope` for the active account and returns that
    /// account's engine. The operation the ticket authorises runs on this
    /// engine, never on one fetched again, so an account switch between the
    /// two cannot move it to an account the ticket was not issued for.
    pub(crate) async fn redeem_reauth(
        &self,
        ticket: &ReauthTicket,
        scope: reauth::ReauthScope,
    ) -> Result<Arc<MobileEngine>> {
        let engine = self.engine().await?;
        self.redeem_reauth_in(&engine, ticket, scope)?;
        Ok(engine)
    }

    /// Spends `ticket` on `scope` for the account of `engine`, which the
    /// caller then runs the operation on.
    pub(crate) fn redeem_reauth_in(
        &self,
        engine: &MobileEngine,
        ticket: &ReauthTicket,
        scope: reauth::ReauthScope,
    ) -> Result<()> {
        let did = engine.identity().did.clone();
        let ticket = Ticket::from_id(nonce_of(&ticket.id)?);
        let now = self.reauth_now();
        self.reauth_tickets()
            .redeem(&self.lock_generation, ticket, scope, &did, now)
            .map_err(refusal)
    }

    /// Spends `ticket` on an export that needs the user's acknowledgement
    /// of its risk, refusing a ticket whose challenge recorded none.
    /// Returns the engine of the account the ticket was spent for, which
    /// the export reads.
    pub(crate) async fn redeem_acknowledged_export(
        &self,
        ticket: &ReauthTicket,
    ) -> Result<Arc<MobileEngine>> {
        let engine = self.engine().await?;
        let did = engine.identity().did.clone();
        let ticket = Ticket::from_id(nonce_of(&ticket.id)?);
        let now = self.reauth_now();
        self.reauth_tickets()
            .redeem_acknowledged(&self.lock_generation, ticket, &did, now)
            .map_err(refusal)?;
        Ok(engine)
    }

    /// Checks `signature` over `message` with the enrolled presence key.
    pub(crate) async fn verify_presence(&self, message: &[u8], signature: &[u8]) -> Result<()> {
        let enrolled = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(locked)?;
            unlocked.contents.presence_public_key.clone()
        };
        let enrolled = enrolled.ok_or_else(|| {
            DernError::new("no presence key is enrolled on this device; use the passphrase")
        })?;
        PresenceKey::from_bytes(&enrolled)
            .map_err(presence_error)?
            .verify(message, signature)
            .map_err(presence_error)
    }

    /// Seals `sec1` as the presence key with `current`, which must open the
    /// keyring and hold the active account, unless it is sealed already.
    async fn seal_presence_key(&self, current: &Protection, sec1: Vec<u8>) -> Result<()> {
        let generation = self.lock_generation();
        let active_did = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(locked)?;
            if unlocked.contents.presence_public_key.as_deref() == Some(sec1.as_slice()) {
                return Ok(());
            }
            unlocked.engine.identity().did.clone()
        };
        let path = self.keyring_path();
        let protector = current.protector()?;
        let sealed = sec1.clone();
        self.check_unlock_secret(current, move || {
            Keyring::new(&path, protector).update(|contents| {
                contents.sync_active_profile();
                if !has_identity_for(contents, &active_did) {
                    return Err(dern_core::Error::NotAuthorized(
                        "re-authentication failed: active account profile missing from keyring"
                            .into(),
                    ));
                }
                contents.presence_public_key = Some(sealed);
                Ok(())
            })
        })
        .await?;
        let mut guard = self.unlocked.lock().await;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let unlocked = guard.as_mut().ok_or_else(locked)?;
        unlocked.contents.presence_public_key = Some(sec1);
        Ok(())
    }
}

/// The message a presence key signs to vouch for user verification in a
/// passkey ceremony: `"dern-passkey-uv-v1" || client_data_hash`. Sign these
/// bytes with the enrolled presence key, after a fresh biometric or
/// device-credential check, and pass the signature to
/// [`DernClient::assert_passkey_with_presence`].
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes Vec arguments by value.
pub fn passkey_user_verification_message(client_data_hash: Vec<u8>) -> Result<Vec<u8>> {
    let hash: [u8; 32] = client_data_hash
        .as_slice()
        .try_into()
        .map_err(|_| DernError::new("the client data hash must be 32 bytes"))?;
    Ok(presence::user_verification_message(&hash))
}

/// The message a presence key signs to vouch for user verification when a
/// passkey is created: `"dern-passkey-uv-create-v1" || SHA-256(challenge)`,
/// where the challenge is `challenge_b64` decoded as
/// [`DernClient::create_passkey_for_caller_with_presence`] decodes it. Sign
/// these bytes with the enrolled presence key, after a fresh biometric or
/// device-credential check.
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes String arguments by value.
pub fn passkey_registration_verification_message(challenge_b64: String) -> Result<Vec<u8>> {
    let challenge = crate::passkeys::decode_challenge_b64(&challenge_b64)?;
    Ok(presence::registration_verification_message(&challenge))
}
