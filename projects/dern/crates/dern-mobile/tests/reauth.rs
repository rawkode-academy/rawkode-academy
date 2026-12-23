//! Re-authentication tickets with verifiable presence (WP-C4): a fake
//! presence signer plays the Android Keystore or Secure Enclave key, signing
//! exactly `Challenge::signed_message`.

use std::sync::Arc;

use dern_mobile::{
    CallerInfo, DernClient, PasskeyAssertionParams, PasskeyCreateParams, Protection,
    ReauthChallenge, ReauthProof, ReauthScope, ReauthTicket, SessionPolicy, SponsorListener,
    UnlockOrigin, passkey_assertion_client_data, passkey_registration_verification_message,
    passkey_user_verification_message,
};
use dern_session::ManualClock;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::pkcs8::EncodePublicKey as _;

mod common;

use common::{DID, SECOND_DID, SECRET, add_second_account, app, enrolled, home_of, key, wrong_key};

const PASSPHRASE: &str = "a long and memorable passphrase";

/// The platform's presence key, as a test double.
struct PresenceSigner(SigningKey);

impl PresenceSigner {
    fn new(seed: u8) -> Self {
        Self(SigningKey::from_slice(&[seed; 32]).unwrap())
    }

    /// The public key as Android's `PublicKey.getEncoded()` gives it.
    fn public_key(&self) -> Vec<u8> {
        self.0
            .verifying_key()
            .to_public_key_der()
            .unwrap()
            .into_vec()
    }

    /// Signs as `SHA256withECDSA` does, after the (here imaginary) prompt.
    fn sign(&self, message: &[u8]) -> Vec<u8> {
        let signature: Signature = self.0.sign(message);
        signature.to_der().as_bytes().to_vec()
    }

    fn prove(&self, challenge: &ReauthChallenge) -> ReauthProof {
        ReauthProof::PresenceSignature {
            signature: self.sign(&challenge.signed_message),
        }
    }
}

fn passphrase() -> Protection {
    Protection::Passphrase {
        passphrase: PASSPHRASE.into(),
    }
}

/// An unlocked client on an enrolled device with `signer` enrolled.
async fn unlocked_with_presence(
    dir: &tempfile::TempDir,
    signer: &PresenceSigner,
) -> (Arc<DernClient>, String) {
    let vault = enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(dir), app()).await;
    client
        .unlock_enrolling_presence_key(key(), UnlockOrigin::App, signer.public_key())
        .await
        .unwrap();
    (client, vault)
}

async fn ticket(
    client: &DernClient,
    signer: &PresenceSigner,
    scope: ReauthScope,
    acknowledged_risk: bool,
) -> ReauthTicket {
    let challenge = client.begin_reauth(scope, acknowledged_risk).await.unwrap();
    client
        .complete_reauth(challenge.nonce.clone(), signer.prove(&challenge))
        .await
        .unwrap()
}

fn refused_as_reauth(error: &dern_mobile::DernError) {
    let message = error.to_string();
    assert!(
        message.contains("re-authentication") || message.contains("presence"),
        "{message}"
    );
}

#[tokio::test]
async fn the_challenge_names_the_account_and_signs_the_length_prefixed_message() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let challenge = client
        .begin_reauth(ReauthScope::AddDevice, false)
        .await
        .unwrap();
    assert_eq!(challenge.did, DID);
    assert_eq!(challenge.nonce.len(), 32);
    assert_eq!(challenge.expires_in_secs, 60);
    let mut expected = b"dern-reauth-v1".to_vec();
    expected.extend_from_slice(&challenge.nonce);
    expected.push(10);
    expected.extend_from_slice(b"add-device");
    expected.extend_from_slice(DID.as_bytes());
    assert_eq!(challenge.signed_message, expected);
    // Only an export takes an acknowledgement.
    assert!(client.begin_reauth(ReauthScope::Purge, true).await.is_err());
    // Nothing is issued while locked.
    client.lock().await;
    assert!(
        client
            .begin_reauth(ReauthScope::Export, false)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_presence_signed_ticket_exports_once() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let t = ticket(&client, &signer, ReauthScope::Export, true).await;
    assert_eq!(t.scope, ReauthScope::Export);
    assert!(!format!("{t:?}").contains(&format!("{:?}", t.id)));
    let exported = client
        .export_plaintext_with_reauth("json".into(), t.clone(), false)
        .await
        .unwrap();
    assert!(exported.contents.contains(SECRET));
    let error = client
        .export_plaintext_with_reauth("json".into(), t, false)
        .await
        .unwrap_err();
    refused_as_reauth(&error);

    let t = ticket(&client, &signer, ReauthScope::Export, false).await;
    let backup = client
        .export_dern_backup_with_reauth(t, "backup password".into())
        .await
        .unwrap();
    let header = dern_mobile::inspect_dern_backup(backup.contents).unwrap();
    assert_eq!(header.account_did.as_deref(), Some(DID));
}

#[tokio::test]
async fn the_risk_acknowledgement_is_bound_to_the_export_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    // A ticket issued without the acknowledgement cannot export plaintext
    // or CXF, and the refusal spends it.
    let t = ticket(&client, &signer, ReauthScope::Export, false).await;
    let error = client
        .export_plaintext_with_reauth("csv".into(), t.clone(), false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not acknowledged"), "{error}");
    assert!(
        client
            .export_dern_backup_with_reauth(t, "backup password".into())
            .await
            .is_err()
    );
    let t = ticket(&client, &signer, ReauthScope::Export, false).await;
    let error = client
        .export_passkeys_cxf_with_reauth(None, t)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("not acknowledged"), "{error}");
    let t = ticket(&client, &signer, ReauthScope::Export, true).await;
    assert!(
        client
            .export_passkeys_cxf_with_reauth(None, t)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_ticket_is_refused_for_another_scope_after_sixty_seconds_and_after_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let signer = PresenceSigner::new(3);
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    client
        .unlock_enrolling_presence_key(key(), UnlockOrigin::App, signer.public_key())
        .await
        .unwrap();
    let looser = SessionPolicy {
        idle_ttl_secs: 600,
        background_grace_secs: 0,
    };

    // Another scope.
    let t = ticket(&client, &signer, ReauthScope::Export, true).await;
    let error = client
        .set_session_policy_with_reauth(looser, Some(t.clone()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("another operation"), "{error}");
    // ...and the refusal spent it.
    assert!(
        client
            .export_plaintext_with_reauth("json".into(), t, false)
            .await
            .is_err()
    );

    // Sixty seconds on the boot clock.
    let t = ticket(&client, &signer, ReauthScope::LoosenPolicy, false).await;
    clock.advance(59);
    client.record_activity().await;
    assert_eq!(
        client
            .set_session_policy_with_reauth(looser, Some(t))
            .await
            .unwrap(),
        looser
    );
    let t = ticket(&client, &signer, ReauthScope::Export, true).await;
    clock.advance(60);
    client.record_activity().await;
    let error = client
        .export_plaintext_with_reauth("json".into(), t, false)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("expired"), "{error}");
    // A challenge expires the same way: answering it late gives no ticket.
    let challenge = client
        .begin_reauth(ReauthScope::Export, true)
        .await
        .unwrap();
    clock.advance(60);
    client.record_activity().await;
    let error = client
        .complete_reauth(challenge.nonce.clone(), signer.prove(&challenge))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("expired"), "{error}");

    // A lock voids tickets and challenges.
    let t = ticket(&client, &signer, ReauthScope::Export, true).await;
    let challenge = client
        .begin_reauth(ReauthScope::Export, true)
        .await
        .unwrap();
    client.lock().await;
    client.unlock(key()).await.unwrap();
    let error = client
        .export_plaintext_with_reauth("json".into(), t, false)
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    let error = client
        .complete_reauth(challenge.nonce.clone(), signer.prove(&challenge))
        .await
        .unwrap_err();
    refused_as_reauth(&error);
}

#[tokio::test]
async fn a_cached_device_key_with_no_new_signature_cannot_produce_a_ticket() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let signer = PresenceSigner::new(3);
    let client = DernClient::with_session(home_of(&dir), app()).await;
    client.unlock(key()).await.unwrap();
    // No presence key yet: no signature counts.
    assert!(!client.presence_key_enrolled().await.unwrap());
    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    let error = client
        .complete_reauth(challenge.nonce.clone(), signer.prove(&challenge))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("no presence key"), "{error}");
    // The device key the app holds is not a passphrase either.
    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    let cached_key = String::from_utf8_lossy(&[7; 32]).into_owned();
    assert!(
        client
            .complete_reauth(
                challenge.nonce.clone(),
                ReauthProof::Passphrase {
                    passphrase: cached_key
                }
            )
            .await
            .is_err()
    );

    client
        .enrol_presence_key(key(), signer.public_key())
        .await
        .unwrap();
    // An old signature, replayed for a new challenge, proves nothing: the
    // nonce makes every signature post-date its challenge.
    let first = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    let old_signature = signer.sign(&first.signed_message);
    client
        .complete_reauth(
            first.nonce.clone(),
            ReauthProof::PresenceSignature {
                signature: old_signature.clone(),
            },
        )
        .await
        .unwrap();
    let second = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    let error = client
        .complete_reauth(
            second.nonce.clone(),
            ReauthProof::PresenceSignature {
                signature: old_signature,
            },
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("does not verify"), "{error}");
    // A failed proof spends the challenge, so even a good one comes too late.
    let error = client
        .complete_reauth(second.nonce.clone(), signer.prove(&second))
        .await
        .unwrap_err();
    refused_as_reauth(&error);
}

#[tokio::test]
async fn a_signature_by_another_key_or_over_another_message_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    assert!(
        client
            .complete_reauth(
                challenge.nonce.clone(),
                PresenceSigner::new(4).prove(&challenge)
            )
            .await
            .is_err()
    );
    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    let mut other_scope = challenge.clone();
    other_scope.signed_message = {
        let mut message = b"dern-reauth-v1".to_vec();
        message.extend_from_slice(&challenge.nonce);
        message.push(6);
        message.extend_from_slice(b"export");
        message.extend_from_slice(DID.as_bytes());
        message
    };
    assert!(
        client
            .complete_reauth(challenge.nonce.clone(), signer.prove(&other_scope))
            .await
            .is_err()
    );
    // A nonce that was never issued.
    assert!(
        client
            .complete_reauth(vec![0; 32], signer.prove(&challenge))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn enrolling_a_presence_key_needs_the_unlock_secret() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let attacker = PresenceSigner::new(9);
    // Being unlocked is not enough to replace the key.
    assert!(
        client
            .enrol_presence_key(wrong_key(), attacker.public_key())
            .await
            .is_err()
    );
    assert!(
        client
            .enrol_presence_key(key(), b"not a key".to_vec())
            .await
            .is_err()
    );
    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    assert!(
        client
            .complete_reauth(challenge.nonce.clone(), attacker.prove(&challenge))
            .await
            .is_err()
    );
    // Nor while locked.
    client.lock().await;
    assert!(
        client
            .enrol_presence_key(key(), attacker.public_key())
            .await
            .is_err()
    );
    // A malformed key is refused before anything unlocks.
    assert!(
        client
            .unlock_enrolling_presence_key(key(), UnlockOrigin::App, vec![1, 2, 3])
            .await
            .is_err()
    );
    assert_eq!(client.status().await, dern_mobile::DeviceStatus::Locked);
}

#[tokio::test]
async fn a_keyring_sealed_before_presence_enrolment_opens_and_enrols_on_unlock() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let signer = PresenceSigner::new(3);
    // The fixture keyring predates presence keys: it opens as it is.
    let client = DernClient::with_session(home_of(&dir), app()).await;
    client.unlock(key()).await.unwrap();
    assert!(!client.presence_key_enrolled().await.unwrap());
    assert!(
        !client
            .presence_key_enrolled_is(signer.public_key())
            .await
            .unwrap()
    );
    client.lock().await;
    client
        .unlock_enrolling_presence_key(key(), UnlockOrigin::App, signer.public_key())
        .await
        .unwrap();
    assert!(client.presence_key_enrolled().await.unwrap());
    // The key matches whether it is given as SubjectPublicKeyInfo or SEC1.
    assert!(
        client
            .presence_key_enrolled_is(signer.public_key())
            .await
            .unwrap()
    );
    let sec1 = signer
        .0
        .verifying_key()
        .to_sec1_point(false)
        .as_bytes()
        .to_vec();
    assert!(client.presence_key_enrolled_is(sec1).await.unwrap());
    // Another key the platform made is not the enrolled one.
    assert!(
        !client
            .presence_key_enrolled_is(PresenceSigner::new(9).public_key())
            .await
            .unwrap()
    );
    assert!(
        client
            .presence_key_enrolled_is(vec![1, 2, 3])
            .await
            .is_err()
    );

    // Sealed in the keyring: a new process sees it after a plain unlock.
    drop(client);
    let restarted = DernClient::with_session(home_of(&dir), app()).await;
    restarted.unlock(key()).await.unwrap();
    assert!(restarted.presence_key_enrolled().await.unwrap());
    ticket(&restarted, &signer, ReauthScope::AddDevice, false).await;

    // A platform that invalidated its key enrols a new one at the next
    // unlock, and the old one stops counting.
    restarted.lock().await;
    let replacement = PresenceSigner::new(5);
    restarted
        .unlock_enrolling_presence_key(key(), UnlockOrigin::App, replacement.public_key())
        .await
        .unwrap();
    let challenge = restarted
        .begin_reauth(ReauthScope::AddDevice, false)
        .await
        .unwrap();
    assert!(
        restarted
            .complete_reauth(challenge.nonce.clone(), signer.prove(&challenge))
            .await
            .is_err()
    );
    ticket(&restarted, &replacement, ReauthScope::AddDevice, false).await;
}

#[tokio::test]
async fn a_passphrase_proof_is_counted_by_the_limiter() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    client.unlock(key()).await.unwrap();
    client.change_protection(key(), passphrase()).await.unwrap();

    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    client
        .complete_reauth(
            challenge.nonce.clone(),
            ReauthProof::Passphrase {
                passphrase: PASSPHRASE.into(),
            },
        )
        .await
        .unwrap();

    for _ in 0..5 {
        let challenge = client
            .begin_reauth(ReauthScope::Purge, false)
            .await
            .unwrap();
        assert!(
            client
                .complete_reauth(
                    challenge.nonce.clone(),
                    ReauthProof::Passphrase {
                        passphrase: "wrong".into(),
                    },
                )
                .await
                .is_err()
        );
    }
    let challenge = client
        .begin_reauth(ReauthScope::Purge, false)
        .await
        .unwrap();
    let error = client
        .complete_reauth(
            challenge.nonce.clone(),
            ReauthProof::Passphrase {
                passphrase: PASSPHRASE.into(),
            },
        )
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("too many wrong attempts"),
        "{error}"
    );
}

/// Never asked: every call below fails before a device could be shown.
struct NoSponsor;

impl SponsorListener for NoSponsor {
    fn show_ticket(&self, _ticket: String) {
        panic!("no pairing ticket may be shown without re-authentication");
    }

    fn approve(&self, _name: String, _kind: String, _code: String) -> bool {
        false
    }
}

fn forged() -> ReauthTicket {
    ReauthTicket {
        id: vec![1; 32],
        scope: ReauthScope::AddDevice,
    }
}

#[tokio::test]
async fn add_device_owner_grant_and_confirm_account_without_a_ticket_fail() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, vault) = unlocked_with_presence(&dir, &signer).await;

    let error = client
        .add_device_with_reauth(forged(), None, Arc::new(NoSponsor))
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    // A ticket for another operation does not add a device either.
    let purge = ticket(&client, &signer, ReauthScope::Purge, false).await;
    let error = client
        .add_device_with_reauth(purge, None, Arc::new(NoSponsor))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("another operation"), "{error}");

    let error = client
        .share_vault_with_reauth(
            vault.clone(),
            "did:plc:bob".into(),
            "owner".into(),
            None,
            None,
        )
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    let error = client
        .share_vault_with_reauth(
            vault.clone(),
            "did:plc:bob".into(),
            "owner".into(),
            None,
            Some(forged()),
        )
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    let error = client
        .share_item_with_reauth(
            vault.clone(),
            "Bank".into(),
            "did:plc:bob".into(),
            "owner".into(),
            None,
            None,
        )
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    // A reader grant needs no ticket: it fails later, for its own reasons.
    let error = client
        .share_vault_with_reauth(vault, "did:plc:bob".into(), "reader".into(), None, None)
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("re-authentication"), "{error}");

    let error = client
        .confirm_account_with_reauth("did:plc:bob".into(), "AAAA BBBB".into(), forged())
        .await
        .unwrap_err();
    refused_as_reauth(&error);

    let error = client
        .delete_passkey_with_reauth("Personal".into(), "Bank".into(), None, forged())
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    let error = client
        .purge_pds_and_reset_with_reauth(DID.into(), forged(), false)
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    let error = client
        .change_protection_with_reauth(forged(), passphrase())
        .await
        .unwrap_err();
    refused_as_reauth(&error);
}

#[tokio::test]
async fn loosening_the_policy_needs_a_loosen_policy_ticket_and_tightening_none() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let tighter = SessionPolicy {
        idle_ttl_secs: 60,
        background_grace_secs: 0,
    };
    let looser = SessionPolicy {
        idle_ttl_secs: 900,
        background_grace_secs: 30,
    };
    assert_eq!(
        client
            .set_session_policy_with_reauth(tighter, None)
            .await
            .unwrap(),
        tighter
    );
    let error = client
        .set_session_policy_with_reauth(looser, None)
        .await
        .unwrap_err();
    refused_as_reauth(&error);
    assert_eq!(client.session_policy(), tighter);
    let t = ticket(&client, &signer, ReauthScope::LoosenPolicy, false).await;
    assert_eq!(
        client
            .set_session_policy_with_reauth(looser, Some(t))
            .await
            .unwrap(),
        looser
    );
}

#[tokio::test]
async fn a_protection_change_with_a_ticket_keeps_the_presence_key() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let t = ticket(&client, &signer, ReauthScope::ChangeProtection, false).await;
    client
        .change_protection_with_reauth(t, passphrase())
        .await
        .unwrap();
    client.lock().await;
    assert!(client.unlock(key()).await.is_err());
    client.unlock(passphrase()).await.unwrap();
    assert!(client.presence_key_enrolled().await.unwrap());
    ticket(&client, &signer, ReauthScope::Export, true).await;
}

#[tokio::test]
async fn passkey_user_verification_comes_from_a_presence_signature() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let hash = [8u8; 32];
    let message = passkey_user_verification_message(hash.to_vec()).unwrap();
    assert!(message.starts_with(b"dern-passkey-uv-v1"));
    assert!(passkey_user_verification_message(vec![1; 31]).is_err());
    let params = |client_data_hash_b64: Option<String>| PasskeyAssertionParams {
        vault: None,
        rp_id: "example.com".into(),
        origin: "https://example.com".into(),
        challenge_b64: String::new(),
        allow_credentials_b64: Vec::new(),
        client_data_hash_b64,
        item_name_or_id: None,
        user_verified: true,
    };
    let hash_b64 = dern_core::encoding::b64(&hash);
    // A signature by another key, or over another hash, fails the call.
    let error = client
        .assert_passkey_with_presence(
            params(Some(hash_b64.clone())),
            Some(PresenceSigner::new(4).sign(&message)),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("does not verify"), "{error}");
    let other = passkey_user_verification_message(vec![9; 32]).unwrap();
    assert!(
        client
            .assert_passkey_with_presence(params(Some(hash_b64.clone())), Some(signer.sign(&other)))
            .await
            .is_err()
    );
    // A re-authentication signature is not a user-verification one.
    let challenge = client
        .begin_reauth(ReauthScope::Export, false)
        .await
        .unwrap();
    assert!(
        client
            .assert_passkey_with_presence(
                params(Some(hash_b64.clone())),
                Some(signer.sign(&challenge.signed_message))
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("does not verify")
    );
    // Without a hash there is nothing to vouch for.
    assert!(
        client
            .assert_passkey_with_presence(params(None), Some(signer.sign(&message)))
            .await
            .is_err()
    );
    // A valid signature passes the check; the assertion then fails only
    // because this vault holds no passkey for the site.
    let error = client
        .assert_passkey_with_presence(params(Some(hash_b64)), Some(signer.sign(&message)))
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("verify"), "{error}");
}

#[tokio::test]
async fn a_caller_bound_registration_takes_user_verification_from_a_proof() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, vault) = unlocked_with_presence(&dir, &signer).await;
    let challenge_b64 = dern_core::encoding::b64(b"a registration challenge");
    let create = || PasskeyCreateParams {
        vault: vault.clone(),
        rp_id: "example.com".into(),
        rp_name: None,
        origin: "https://evil.example".into(),
        user_handle_b64: dern_core::encoding::b64(b"alice"),
        user_name: "alice".into(),
        user_display_name: None,
        challenge_b64: challenge_b64.clone(),
        pub_key_cred_params: vec![-7],
        exclude_credentials_b64: Vec::new(),
        item_name: Some("example".into()),
        attach_to_login: None,
        user_verified: true,
    };
    let registration = passkey_registration_verification_message(challenge_b64.clone()).unwrap();
    assert!(registration.starts_with(b"dern-passkey-uv-create-v1"));
    assert!(passkey_registration_verification_message(String::new()).is_err());
    let hash = [8u8; 32];
    let assertion_message = passkey_user_verification_message(hash.to_vec()).unwrap();
    let challenge = client
        .begin_reauth(ReauthScope::Export, false)
        .await
        .unwrap();

    // A signature by another key, over another ceremony's message or over a
    // re-authentication challenge creates nothing.
    for wrong in [
        PresenceSigner::new(4).sign(&registration),
        signer.sign(&assertion_message),
        signer.sign(
            &passkey_registration_verification_message(dern_core::encoding::b64(b"other")).unwrap(),
        ),
        signer.sign(&challenge.signed_message),
    ] {
        let error = client
            .create_passkey_for_caller_with_presence(create(), CallerInfo::InApp, Some(wrong))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("does not verify"), "{error}");
    }
    let stored = client
        .list_passkeys(None, Some("example.com".into()))
        .await
        .unwrap();
    assert_eq!(stored, Vec::new());
    // A caller that may not act for the relying party is refused before the
    // proof is looked at.
    let error = client
        .create_passkey_for_caller_with_presence(
            create(),
            CallerInfo::AndroidBrowser {
                package: "com.example.untrusted".into(),
                cert_sha256s: vec!["00".repeat(32)],
                claimed_origin: "https://example.com".into(),
                android_build_type: None,
            },
            Some(signer.sign(&registration)),
        )
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("verify"), "{error}");
    // The registration proof passes the check; creating then fails only
    // because this test account has no reachable PDS.
    let error = client
        .create_passkey_for_caller_with_presence(
            create(),
            CallerInfo::InApp,
            Some(signer.sign(&registration)),
        )
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("verify"), "{error}");
}

#[tokio::test]
async fn a_caller_bound_assertion_takes_user_verification_from_a_proof() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let hash = [8u8; 32];
    let assertion_message = passkey_user_verification_message(hash.to_vec()).unwrap();
    let registration =
        passkey_registration_verification_message(dern_core::encoding::b64(&hash)).unwrap();
    let challenge = client
        .begin_reauth(ReauthScope::Export, false)
        .await
        .unwrap();
    let assertion = |client_data_hash_b64: Option<String>| PasskeyAssertionParams {
        vault: None,
        rp_id: "example.com".into(),
        origin: "https://evil.example".into(),
        challenge_b64: String::new(),
        allow_credentials_b64: Vec::new(),
        client_data_hash_b64,
        item_name_or_id: None,
        user_verified: true,
    };
    let hash_b64 = dern_core::encoding::b64(&hash);
    for wrong in [
        PresenceSigner::new(4).sign(&assertion_message),
        signer.sign(&registration),
        signer.sign(&challenge.signed_message),
    ] {
        let error = client
            .assert_passkey_for_caller_with_presence(
                assertion(Some(hash_b64.clone())),
                CallerInfo::InApp,
                Some(wrong),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("does not verify"), "{error}");
    }
    // Without a hash there is nothing to vouch for.
    assert!(
        client
            .assert_passkey_for_caller_with_presence(
                assertion(None),
                CallerInfo::InApp,
                Some(signer.sign(&assertion_message)),
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("client data hash")
    );
    // A valid proof passes the check; the assertion then fails only because
    // this vault holds no passkey for the site.
    let error = client
        .assert_passkey_for_caller_with_presence(
            assertion(Some(hash_b64)),
            CallerInfo::InApp,
            Some(signer.sign(&assertion_message)),
        )
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("verify"), "{error}");
}

#[tokio::test]
async fn a_caller_without_a_hash_gets_rust_client_data_to_prove_over() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, _) = unlocked_with_presence(&dir, &signer).await;
    let challenge_b64 = dern_core::encoding::b64(b"an assertion challenge");
    let data = passkey_assertion_client_data(
        "example.com".into(),
        challenge_b64.clone(),
        CallerInfo::InApp,
    )
    .await
    .unwrap();
    let json = dern_core::encoding::unb64(&data.client_data_json_b64).unwrap();
    let json = String::from_utf8(json).unwrap();
    // The origin is Rust's, from the caller; the client names none.
    assert!(json.contains(r#""origin":"https://example.com""#), "{json}");
    assert!(json.contains(r#""type":"webauthn.get""#), "{json}");
    let hash = dern_core::encoding::sha256(json.as_bytes());
    assert_eq!(data.client_data_hash_b64, dern_core::encoding::b64(&hash));

    // A caller that states an origin it may not is refused.
    let refused = passkey_assertion_client_data(
        "example.com".into(),
        challenge_b64.clone(),
        CallerInfo::AndroidBrowser {
            package: "com.example.untrusted".into(),
            cert_sha256s: vec!["00".repeat(32)],
            claimed_origin: "https://example.com".into(),
            android_build_type: None,
        },
    )
    .await;
    assert!(refused.is_err());

    // A presence proof over the hash passes; the assertion then fails only
    // because this vault holds no passkey for the site.
    let message = passkey_user_verification_message(hash.to_vec()).unwrap();
    let error = client
        .assert_passkey_for_caller_with_presence(
            PasskeyAssertionParams {
                vault: None,
                rp_id: "example.com".into(),
                origin: String::new(),
                challenge_b64,
                allow_credentials_b64: Vec::new(),
                client_data_hash_b64: Some(data.client_data_hash_b64),
                item_name_or_id: None,
                user_verified: false,
            },
            CallerInfo::InApp,
            Some(signer.sign(&message)),
        )
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("verify"), "{error}");
}

#[tokio::test]
async fn a_ticket_is_refused_after_a_switch_to_another_account() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, vault) = unlocked_with_presence(&dir, &signer).await;
    add_second_account(dir.path());
    let did = String::from(DID);
    for scope in [
        ReauthScope::ConfirmAccount,
        ReauthScope::GrantOwner,
        ReauthScope::DeletePasskey,
        ReauthScope::Export,
    ] {
        let issued = ticket(&client, &signer, scope, scope == ReauthScope::Export).await;
        assert_eq!(
            client.switch_account(SECOND_DID.into()).await.unwrap().did,
            SECOND_DID
        );
        let error = match scope {
            ReauthScope::ConfirmAccount => client
                .confirm_account_with_reauth(did.clone(), "ab".repeat(32), issued)
                .await
                .unwrap_err(),
            ReauthScope::GrantOwner => client
                .share_vault_with_reauth(
                    vault.clone(),
                    "did:plc:carol".into(),
                    "owner".into(),
                    None,
                    Some(issued),
                )
                .await
                .unwrap_err(),
            ReauthScope::DeletePasskey => client
                .delete_passkey_with_reauth(vault.clone(), "Bank".into(), None, issued)
                .await
                .unwrap_err(),
            _ => client
                .export_dern_backup_with_reauth(issued, "a backup password".into())
                .await
                .unwrap_err(),
        };
        assert!(
            error.to_string().contains("another account"),
            "{scope:?}: {error}"
        );
        client.switch_account(did.clone()).await.unwrap();
    }
}

#[tokio::test]
async fn an_enrolled_presence_key_refuses_user_verification_on_the_apps_word() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, vault) = unlocked_with_presence(&dir, &signer).await;
    let assertion = |user_verified: bool| PasskeyAssertionParams {
        vault: None,
        rp_id: "example.com".into(),
        origin: String::new(),
        challenge_b64: String::new(),
        allow_credentials_b64: Vec::new(),
        client_data_hash_b64: Some(dern_core::encoding::b64(&[8u8; 32])),
        item_name_or_id: None,
        user_verified,
    };
    let create = |user_verified: bool| PasskeyCreateParams {
        vault: vault.clone(),
        rp_id: "example.com".into(),
        rp_name: None,
        origin: String::new(),
        user_handle_b64: dern_core::encoding::b64(b"alice"),
        user_name: "alice".into(),
        user_display_name: None,
        challenge_b64: dern_core::encoding::b64(b"a registration challenge"),
        pub_key_cred_params: vec![-7],
        exclude_credentials_b64: Vec::new(),
        item_name: Some("example".into()),
        attach_to_login: None,
        user_verified,
    };

    // A key that cannot sign, or an enrolment check the app could not
    // answer, must not turn into the app's word for user verification.
    let error = client
        .assert_passkey_for_caller(assertion(true), CallerInfo::InApp)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("presence key"), "{error}");
    let error = client
        .create_passkey_for_caller(create(true), CallerInfo::InApp)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("presence key"), "{error}");
    let stored = client
        .list_passkeys(None, Some("example.com".into()))
        .await
        .unwrap();
    assert_eq!(stored, Vec::new());

    // Without the flag the calls go on, unverified; the assertion then
    // fails only because this vault holds no passkey for the site.
    let error = client
        .assert_passkey_for_caller(assertion(false), CallerInfo::InApp)
        .await
        .unwrap_err();
    assert!(!error.to_string().contains("presence key"), "{error}");
}

#[tokio::test]
async fn session_client_refuses_unreauthenticated_legacy_sensitive_entrypoints() {
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, vault) = unlocked_with_presence(&dir, &signer).await;

    refused_as_reauth(
        &client
            .confirm_account(DID.into(), "ab".repeat(32))
            .await
            .unwrap_err(),
    );
    refused_as_reauth(
        &client
            .share_vault(vault.clone(), SECOND_DID.into(), "owner".into(), None)
            .await
            .unwrap_err(),
    );
    refused_as_reauth(
        &client
            .share_item(
                vault,
                "Bank".into(),
                SECOND_DID.into(),
                "owner".into(),
                None,
            )
            .await
            .unwrap_err(),
    );
    refused_as_reauth(
        &client
            .add_device(None, Arc::new(NoSponsor))
            .await
            .unwrap_err(),
    );
    refused_as_reauth(&client.run_watchtower(true, false).await.unwrap_err());
    // Session clients must audit via run_watchtower_audit instead.
    assert!(client.run_watchtower_audit(false).await.is_ok());
}

/// A request to fill from the app `package` signed by `cert`, showing
/// `domain`.
fn showing(domain: &str, package: &str, cert: &str) -> dern_mobile::AutofillTarget {
    dern_mobile::AutofillTarget {
        web_domain: Some(domain.into()),
        web_scheme: Some("https".into()),
        app_package: Some(package.into()),
        app_cert_sha256s: vec![cert.into()],
        android_build_type: Some("user".into()),
        service_identifiers: vec![],
    }
}

#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn an_app_the_user_trusts_names_its_site_until_it_is_removed() {
    const BROWSER: &str = "com.example.browser";
    let cert = "ab".repeat(32);
    let other = "cd".repeat(32);
    let dir = tempfile::tempdir().unwrap();
    let signer = PresenceSigner::new(3);
    let (client, vault) = unlocked_with_presence(&dir, &signer).await;
    client
        .create_login(
            vault.clone(),
            dern_mobile::ItemInput {
                name: "GitHub".into(),
                kind: "#Login".into(),
                fields: [
                    ("username", "alice"),
                    ("password", "hunter2"),
                    ("url", "https://github.com"),
                ]
                .into_iter()
                .map(|(key, value)| dern_mobile::ItemField {
                    key: key.into(),
                    value: value.into(),
                    derived: false,
                })
                .collect(),
                notes: None,
            },
        )
        .await
        .unwrap();
    let fill = |domain: &str, package: &str, cert: &str| {
        client.autofill_fill(
            vault.clone(),
            "GitHub".into(),
            showing(domain, package, cert),
            None,
        )
    };
    let certs = || vec![cert.clone()];

    // Out of the box the app's word counts for nothing.
    assert_eq!(client.trusted_apps().await.unwrap(), []);
    assert!(fill("github.com", BROWSER, &cert).await.is_err());

    // A ticket for something else does not trust it.
    let t = ticket(&client, &signer, ReauthScope::LoosenPolicy, false).await;
    assert!(client.trust_app(BROWSER.into(), certs(), t).await.is_err());
    assert!(
        client
            .trust_app(BROWSER.into(), certs(), forged())
            .await
            .is_err()
    );
    assert_eq!(client.trusted_apps().await.unwrap(), []);

    // A refusal says why and leaves the ticket for another app.
    let t = ticket(&client, &signer, ReauthScope::TrustApp, false).await;
    for (package, certs) in [
        ("com.android.chrome", certs()),
        (BROWSER, vec![]),
        (BROWSER, vec![cert.clone(), other.clone()]),
    ] {
        let error = client
            .trust_app(package.into(), certs, t.clone())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("cannot be trusted"), "{error}");
    }
    client.trust_app(BROWSER.into(), certs(), t).await.unwrap();
    assert_eq!(
        client.trusted_apps().await.unwrap(),
        [dern_mobile::TrustedApp {
            package_name: BROWSER.into(),
            cert_sha256: cert.clone(),
        }]
    );
    assert!(
        client
            .is_trusted_app(BROWSER.into(), certs())
            .await
            .unwrap()
    );

    // It now names its site, and gets only that site's login.
    let filled = fill("github.com", BROWSER, &cert).await.unwrap();
    assert_eq!(filled.password.as_deref(), Some("hunter2"));
    assert_eq!(filled.confirmation, None);
    assert!(fill("evil.example", BROWSER, &cert).await.is_err());
    // Another app, or one that took the name with another certificate.
    assert!(
        fill("github.com", "com.example.other", &cert)
            .await
            .is_err()
    );
    assert!(fill("github.com", BROWSER, &other).await.is_err());
    // A trusted browser is never always allowed one login, even when
    // Android does not call it a browser.
    let mut app_only = showing("", BROWSER, &cert);
    app_only.web_domain = None;
    assert!(
        client
            .pin_app_binding(vault.clone(), "GitHub".into(), app_only, false)
            .await
            .is_err()
    );

    // Sealed: it survives a lock, and reads and changes need the unlock.
    client.lock().await;
    assert!(client.trusted_apps().await.is_err());
    assert!(client.untrust_app(BROWSER.into()).await.is_err());
    client.unlock_from(key(), UnlockOrigin::App).await.unwrap();
    assert!(fill("github.com", BROWSER, &cert).await.is_ok());

    // Removing it takes effect at once and needs no ticket.
    client.untrust_app(BROWSER.into()).await.unwrap();
    assert_eq!(client.trusted_apps().await.unwrap(), []);
    assert!(fill("github.com", BROWSER, &cert).await.is_err());
}
