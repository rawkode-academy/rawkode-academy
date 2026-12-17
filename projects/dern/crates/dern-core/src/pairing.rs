//! Device pairing as two state machines: the [`Sponsor`] (an enrolled full
//! device) and the [`Joiner`] (the new device).
//!
//! The sponsor certifies the joiner with its own device key, vouching for
//! it ([`Certifier::Device`]), or with the root key when the user entered
//! a recovery credential ([`Certifier::Root`]). A vouched certificate counts only
//! while every device above it is unrevoked, so the welcome carries the
//! sponsor's own chain for the joiner to check.
//!
//! One device shows a ticket holding a random 256-bit pairing secret, and the
//! other scans or pastes it; either side can show it. The devices then meet
//! in a private mailbox on their account's PDS, named by a value derived
//! from the secret ([`PairingSecret::session_id`]). The secret never crosses
//! the network: it derives an XChaCha20-Poly1305 AEAD key that encrypts and
//! authenticates every pairing message (including `Reject`), binding the
//! session id, sender role and sequence number in AAD. Neither the PDS nor
//! anyone without the ticket can read device names or inject or forge
//! messages.
//!
//! The ticket can leak (a photographed QR code, shell history), so the user
//! also compares and explicitly confirms an 8-digit code on **both** devices
//! before the sponsor certifies or the joiner stores an identity or pins the
//! root key. Both sides add randomness to the code, and neither can pick its
//! share after seeing the other's: the joiner commits to its nonce in the
//! hello, the sponsor then picks its own nonce, and only then does the joiner
//! reveal its nonce. So someone who holds the ticket cannot grind key pairs or
//! nonces until the codes on the two screens match, whichever side they play.
//! The code also covers the account DID and the sponsor's root record, and the
//! joiner refuses a welcome whose root differs, so confirming the code is what
//! lets the joiner pin that root.
//!
//! ```text
//! Joiner                                     Sponsor
//!   │ Hello{device keys, name, kind, commit} ─▶ │ decrypt/auth (joiner, 0)
//!   │ ◀──────────── Challenge{nonce, did, root}  │
//!   │ Reveal{nonce} ────────────────────────────▶ │ check commit
//!   │ show code, ask approval                    │ show code, ask approval
//!   │ approve                                    │ approve: certify
//!   │ ◀───────────── Welcome{cert, chain, root}  │
//!   │ check did, root, chain, store identity     │
//!   │ Ack ──────────────────────────────────────▶ │ wrap vault keys to device
//! ```
//!
//! No account keys cross the wire: the new device holds only its own keys.

use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::cert::{self, VerifiedDevice};
use crate::crypto::{KemPublicKey, SymmetricKey, VerifyingKey};
use crate::encoding::{Bytes, Transcript};
use crate::fsm::StateMachine;
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::records::{DeviceRecord, RootRecord};
use crate::{Error, Result};

/// Digits in the short authentication string.
pub const SAS_DIGITS: u32 = 8;

/// An AEAD-encrypted and authenticated pairing message sent over the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingMessage {
    /// XChaCha20-Poly1305 nonce (24 bytes).
    pub nonce: Bytes,
    /// Encrypted and authenticated [`PairingPayload`] ciphertext.
    pub ct: Bytes,
}

/// Plaintext pairing protocol message encrypted inside a [`PairingMessage`].
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PairingPayload {
    /// Joiner → sponsor: the new device's public keys.
    #[serde(rename_all = "camelCase")]
    Hello {
        /// ML-DSA-65 key.
        sign_key: Bytes,
        /// X-Wing key.
        kem_key: Bytes,
        /// Requested name.
        name: String,
        /// Requested kind.
        kind: DeviceKind,
        /// Commitment to the joiner's nonce, revealed after the challenge.
        commitment: [u8; 32],
    },
    /// Sponsor → joiner: a fresh nonce mixed into the short code.
    #[serde(rename_all = "camelCase")]
    Challenge {
        /// 32 random bytes.
        nonce: Bytes,
        /// Digest of the hello transcript this challenge responds to.
        hello_digest: [u8; 32],
        /// The sponsor's account DID.
        did: String,
        /// Digest of the sponsor's root record transcript, which the welcome
        /// must carry.
        root_digest: [u8; 32],
    },
    /// Joiner → sponsor: the nonce the hello committed to, mixed into the
    /// short code.
    #[serde(rename_all = "camelCase")]
    Reveal {
        /// 32 random bytes.
        nonce: Bytes,
        /// Digest of the challenge transcript this reveal follows.
        challenge_digest: [u8; 32],
    },
    /// Sponsor → joiner: the certificate.
    #[serde(rename_all = "camelCase")]
    Welcome {
        /// Account DID.
        did: String,
        /// The account's root record.
        root: RootRecord,
        /// The new device's certificate.
        cert: DeviceRecord,
        /// The certificates above it, when a device vouched for it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        chain: Vec<DeviceRecord>,
        /// Digest of the code transcript the user confirmed.
        code_digest: [u8; 32],
    },
    /// Joiner → sponsor: enrollment complete.
    #[serde(rename_all = "camelCase")]
    Ack {
        /// Digest of the welcome transcript being acknowledged.
        welcome_digest: [u8; 32],
    },
    /// Either side: pairing refused.
    Reject {
        /// Human-readable reason.
        reason: String,
    },
}

/// Which side of a pairing a device is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PairingRole {
    /// The new device.
    Joiner,
    /// The enrolled device that certifies it.
    Sponsor,
}

impl PairingRole {
    /// The other side.
    #[must_use]
    pub fn peer(self) -> Self {
        match self {
            Self::Joiner => Self::Sponsor,
            Self::Sponsor => Self::Joiner,
        }
    }

    /// Lower-case name, as stored.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Joiner => "joiner",
            Self::Sponsor => "sponsor",
        }
    }
}

/// One pairing message as left in the session's mailbox.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingPost {
    /// The side that says it sent it.
    pub from: PairingRole,
    /// Position among that side's messages, from 0.
    pub seq: u32,
    /// Encrypted message payload.
    pub message: PairingMessage,
}

/// The secret shared through the ticket.
#[derive(Clone)]
pub struct PairingSecret(Zeroizing<[u8; 32]>);

impl PairingSecret {
    /// Generates a fresh secret.
    #[must_use]
    pub fn generate() -> Self {
        Self(Zeroizing::new(crate::crypto::random()))
    }

    /// Wraps secret bytes from a ticket.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// Raw bytes, for building a ticket.
    #[must_use]
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// Names the session's mailbox without revealing the secret: 32 hex
    /// digits, derived from the secret.
    #[must_use]
    pub fn session_id(&self) -> String {
        let hk = Hkdf::<Sha256>::new(None, self.0.as_ref());
        let mut id = [0u8; 16];
        hk.expand(b"dern/v1/pairing-session", &mut id)
            .expect("valid length");
        crate::encoding::hex(&id)
    }

    fn aead_key(&self) -> SymmetricKey {
        let hk = Hkdf::<Sha256>::new(None, self.0.as_ref());
        let mut k = Zeroizing::new([0u8; 32]);
        hk.expand(b"dern/v1/pairing-aead", k.as_mut())
            .expect("valid length");
        SymmetricKey::from_bytes(*k)
    }

    fn aad(&self, from: PairingRole, seq: u32) -> Vec<u8> {
        let mut t = Transcript::new("dern/v1/pairing-aad");
        t.append_str("session", &self.session_id())
            .append_str("from", from.as_str())
            .append_u64("seq", u64::from(seq));
        t.as_bytes().to_vec()
    }

    /// Encrypts and authenticates `payload` for `(from, seq)` in this session.
    #[must_use]
    pub fn seal_message(
        &self,
        from: PairingRole,
        seq: u32,
        payload: &PairingPayload,
    ) -> PairingMessage {
        let plain =
            Zeroizing::new(serde_json::to_vec(payload).expect("pairing payload serializes"));
        let (nonce, ct) = self.aead_key().seal(&self.aad(from, seq), &plain);
        PairingMessage { nonce, ct }
    }

    /// Decrypts and authenticates a [`PairingMessage`] expected from `(from, seq)`.
    pub fn open_message(
        &self,
        from: PairingRole,
        seq: u32,
        msg: &PairingMessage,
    ) -> Result<PairingPayload> {
        let plain = self.aead_key().open(
            "pairing message",
            &msg.nonce,
            &self.aad(from, seq),
            msg.ct.as_slice(),
        )?;
        serde_json::from_slice(&plain).map_err(|e| Error::malformed("pairing message", e))
    }

    /// Short authentication string both screens display.
    fn sas(&self, challenge: &Transcript) -> String {
        let hk = Hkdf::<Sha256>::new(Some(&challenge.digest()), self.0.as_ref());
        let mut out = [0u8; 8];
        hk.expand(b"dern/v1/pairing-sas", &mut out)
            .expect("valid length");
        let n = u64::from_be_bytes(out) % 10u64.pow(SAS_DIGITS);
        let s = format!("{n:08}");
        format!("{} {}", &s[..4], &s[4..])
    }
}

impl std::fmt::Debug for PairingSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingSecret(..)")
    }
}

fn hello_transcript(
    sign: &Bytes,
    kem: &Bytes,
    name: &str,
    kind: DeviceKind,
    commitment: &[u8; 32],
) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-hello");
    t.append("signKey", sign.as_slice())
        .append("kemKey", kem.as_slice())
        .append_str("name", name)
        .append_str("kind", kind.as_str())
        .append("commitment", commitment);
    t
}

/// Commits to the joiner's nonce, so it is fixed before the sponsor's.
fn nonce_commitment(nonce: &Bytes) -> [u8; 32] {
    let mut t = Transcript::new("dern/v1/pair-commit");
    t.append("nonce", nonce.as_slice());
    t.digest()
}

/// What the short code is derived from: the challenge and the joiner's
/// revealed nonce.
fn code_transcript(challenge: &Transcript, joiner_nonce: &Bytes) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-code");
    t.append("challenge", &challenge.digest())
        .append("joinerNonce", joiner_nonce.as_slice());
    t
}

/// Digest that pins a root record: its content for `did` and the signature.
fn root_digest(did: &str, root: &RootRecord) -> [u8; 32] {
    let mut t = Transcript::new("dern/v1/pair-root");
    t.append("root", &root.transcript(did).digest())
        .append("rootSig", root.sig.as_slice());
    t.digest()
}

fn challenge_transcript(
    hello: &Transcript,
    nonce: &Bytes,
    did: &str,
    root_digest: &[u8; 32],
) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-challenge");
    t.append("hello", &hello.digest())
        .append("nonce", nonce.as_slice())
        .append_str("did", did)
        .append("root", root_digest);
    t
}

fn welcome_transcript(
    code: &Transcript,
    did: &str,
    root: &RootRecord,
    cert: &DeviceRecord,
    chain: &[DeviceRecord],
) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-welcome");
    t.append("code", &code.digest())
        .append_str("did", did)
        .append("root", &root.transcript(did).digest())
        .append("rootSig", root.sig.as_slice())
        .append("cert", &cert.transcript(did).digest())
        .append("certSig", cert.sig.as_slice());
    for link in chain {
        t.append("chain", &link.transcript(did).digest())
            .append("chainSig", link.sig.as_slice());
    }
    t
}

fn ack_transcript(welcome: &Transcript) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-ack");
    t.append("welcome", &welcome.digest());
    t
}

// ─── Sponsor ────────────────────────────────────────────────────────────────

/// What signs the new device's certificate.
#[derive(Debug, Clone)]
pub enum Certifier {
    /// The account keys, unwrapped by a verified credential.
    Root(AccountKeys),
    /// The sponsor's own device keys: it vouches for the new device.
    Device {
        /// The sponsor's keys.
        keys: DeviceKeys,
        /// The certificates above the sponsor's own, then the sponsor's own
        /// certificate, for the joiner to verify the chain.
        chain: Vec<DeviceRecord>,
    },
}

/// What the sponsor needs to certify a new device.
#[derive(Debug, Clone)]
pub struct SponsorContext {
    /// Pairing secret from the joiner's ticket.
    pub secret: PairingSecret,
    /// The sponsor's account.
    pub did: String,
    /// What certifies the new device.
    pub certifier: Certifier,
    /// The published root record.
    pub root: RootRecord,
    /// Current time, for the certificate.
    pub now: u64,
}

/// A device the sponsor saw and is asking the user about.
#[derive(Debug, Clone)]
pub struct PendingDevice {
    /// Its public keys.
    pub public: DevicePublic,
    /// Requested name.
    pub name: String,
    /// Requested kind.
    pub kind: DeviceKind,
    /// Short authentication string to compare.
    pub sas: String,
}

/// A hello the sponsor answered with a challenge, waiting for the joiner to
/// reveal the nonce its hello committed to.
#[derive(Debug, Clone)]
pub struct ChallengedHello {
    public: DevicePublic,
    name: String,
    kind: DeviceKind,
    commitment: [u8; 32],
    challenge: Transcript,
}

/// Sponsor-side pairing state.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum Sponsor {
    /// Waiting for the joiner's hello.
    AwaitingHello(SponsorContext),
    /// Challenge sent; waiting for the joiner to reveal its nonce.
    AwaitingReveal(SponsorContext, Box<ChallengedHello>),
    /// Waiting for the user to approve the device.
    AwaitingApproval(SponsorContext, PendingDevice, Transcript),
    /// Waiting for the joiner's acknowledgement.
    AwaitingAck(SponsorContext, PendingDevice, Transcript),
    /// The device is enrolled.
    Done(PendingDevice),
    /// Pairing was abandoned.
    Failed(String),
}

/// Inputs to [`Sponsor`].
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum SponsorEvent {
    /// A message arrived from the joiner.
    Received(PairingMessage),
    /// The user approved the pending device.
    Approved,
    /// The user rejected the pending device.
    Rejected,
}

/// Work [`Sponsor`] asks its driver to do.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum SponsorEffect {
    /// Send a message to the joiner.
    Send(PairingMessage),
    /// Show the device and its code, and ask the user to approve.
    AskApproval(PendingDevice),
    /// Publish the new device's certificate.
    PublishDevice(DeviceRecord),
    /// Wrap every vault key this account holds to the new device.
    WrapVaultKeys(DevicePublic),
}

impl Sponsor {
    /// Starts a sponsor waiting for a hello.
    #[must_use]
    pub fn new(ctx: SponsorContext) -> Self {
        Self::AwaitingHello(ctx)
    }

    fn on_hello(ctx: SponsorContext, msg: &PairingMessage) -> Result<(Self, Vec<SponsorEffect>)> {
        match ctx.secret.open_message(PairingRole::Joiner, 0, msg)? {
            PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
            PairingPayload::Hello {
                sign_key,
                kem_key,
                name,
                kind,
                commitment,
            } => {
                cert::validate_device_name(&name)?;
                let hello = hello_transcript(&sign_key, &kem_key, &name, kind, &commitment);
                let sign = VerifyingKey::from_bytes(&sign_key)?;
                let kem = KemPublicKey::from_bytes(&kem_key)?;
                let nonce = Bytes::from(crate::crypto::random::<32>());
                let root = root_digest(&ctx.did, &ctx.root);
                let challenge = challenge_transcript(&hello, &nonce, &ctx.did, &root);
                let challenged = Box::new(ChallengedHello {
                    public: DevicePublic {
                        id: DeviceId::of(&sign, &kem),
                        sign,
                        kem,
                    },
                    name,
                    kind,
                    commitment,
                    challenge,
                });
                let challenge_msg = ctx.secret.seal_message(
                    PairingRole::Sponsor,
                    0,
                    &PairingPayload::Challenge {
                        nonce,
                        hello_digest: hello.digest(),
                        did: ctx.did.clone(),
                        root_digest: root,
                    },
                );
                Ok((
                    Self::AwaitingReveal(ctx, challenged),
                    vec![SponsorEffect::Send(challenge_msg)],
                ))
            }
            _ => Err(Error::Protocol("expected hello".into())),
        }
    }

    fn on_reveal(
        ctx: SponsorContext,
        challenged: ChallengedHello,
        msg: &PairingMessage,
    ) -> Result<(Self, Vec<SponsorEffect>)> {
        match ctx.secret.open_message(PairingRole::Joiner, 1, msg)? {
            PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
            PairingPayload::Reveal {
                nonce,
                challenge_digest,
            } => {
                if challenge_digest != challenged.challenge.digest() {
                    return Err(Error::BadSignature("pairing reveal"));
                }
                // The joiner fixed its nonce in the hello, before it saw ours.
                if nonce.as_slice().len() != 32 || nonce_commitment(&nonce) != challenged.commitment
                {
                    return Err(Error::BadSignature("pairing reveal commitment"));
                }
                let code = code_transcript(&challenged.challenge, &nonce);
                let pending = PendingDevice {
                    public: challenged.public,
                    name: challenged.name,
                    kind: challenged.kind,
                    sas: ctx.secret.sas(&code),
                };
                Ok((
                    Self::AwaitingApproval(ctx, pending.clone(), code),
                    vec![SponsorEffect::AskApproval(pending)],
                ))
            }
            _ => Err(Error::Protocol("expected reveal".into())),
        }
    }

    fn on_approved(
        ctx: SponsorContext,
        pending: PendingDevice,
        code: &Transcript,
    ) -> Result<(Self, Vec<SponsorEffect>)> {
        let (cert, chain) = match &ctx.certifier {
            Certifier::Root(account) => (
                cert::certify_device(
                    &ctx.did,
                    account.root(),
                    &pending.public,
                    "Device",
                    pending.kind,
                    ctx.now,
                )?,
                vec![],
            ),
            Certifier::Device { keys, chain } => {
                let root_vk = VerifyingKey::from_bytes(&ctx.root.root_key)?;
                (
                    cert::vouch_for_device(
                        &ctx.did,
                        &root_vk,
                        keys,
                        &pending.public,
                        "Device",
                        pending.kind,
                        ctx.now,
                    )?,
                    chain.clone(),
                )
            }
        };
        let welcome = welcome_transcript(code, &ctx.did, &ctx.root, &cert, &chain);
        let msg = ctx.secret.seal_message(
            PairingRole::Sponsor,
            1,
            &PairingPayload::Welcome {
                did: ctx.did.clone(),
                root: ctx.root.clone(),
                cert: cert.clone(),
                chain,
                code_digest: code.digest(),
            },
        );
        Ok((
            Self::AwaitingAck(ctx, pending, welcome),
            vec![SponsorEffect::PublishDevice(cert), SponsorEffect::Send(msg)],
        ))
    }
}

impl StateMachine for Sponsor {
    type Event = SponsorEvent;
    type Effect = SponsorEffect;

    fn state_name(&self) -> &'static str {
        match self {
            Self::AwaitingHello(_) => "AwaitingHello",
            Self::AwaitingReveal(..) => "AwaitingReveal",
            Self::AwaitingApproval(..) => "AwaitingApproval",
            Self::AwaitingAck(..) => "AwaitingAck",
            Self::Done(_) => "Done",
            Self::Failed(_) => "Failed",
        }
    }

    fn handle(self, event: SponsorEvent) -> Result<(Self, Vec<SponsorEffect>)> {
        let state = self.state_name();
        match (self, event) {
            (Self::AwaitingHello(ctx), SponsorEvent::Received(msg)) => Self::on_hello(ctx, &msg),
            (Self::AwaitingReveal(ctx, challenged), SponsorEvent::Received(msg)) => {
                Self::on_reveal(ctx, *challenged, &msg)
            }
            (Self::AwaitingApproval(ctx, pending, code), SponsorEvent::Approved) => {
                Self::on_approved(ctx, pending, &code)
            }
            (Self::AwaitingApproval(ctx, ..), SponsorEvent::Rejected) => {
                let reject = ctx.secret.seal_message(
                    PairingRole::Sponsor,
                    1,
                    &PairingPayload::Reject {
                        reason: "rejected by user".into(),
                    },
                );
                Ok((
                    Self::Failed("rejected by user".into()),
                    vec![SponsorEffect::Send(reject)],
                ))
            }
            (Self::AwaitingApproval(ctx, ..), SponsorEvent::Received(msg)) => {
                match ctx.secret.open_message(PairingRole::Joiner, 2, &msg)? {
                    PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
                    _ => Err(Error::InvalidTransition {
                        state,
                        event: "Received",
                    }),
                }
            }
            (Self::AwaitingAck(ctx, pending, welcome), SponsorEvent::Received(msg)) => {
                match ctx.secret.open_message(PairingRole::Joiner, 2, &msg)? {
                    PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
                    PairingPayload::Ack { welcome_digest } => {
                        if welcome_digest != ack_transcript_welcome_digest(&welcome) {
                            return Err(Error::BadSignature("pairing ack"));
                        }
                        let effect = SponsorEffect::WrapVaultKeys(pending.public.clone());
                        Ok((Self::Done(pending), vec![effect]))
                    }
                    _ => Err(Error::Protocol("expected ack".into())),
                }
            }
            (_, ev) => Err(Error::InvalidTransition {
                state,
                event: match ev {
                    SponsorEvent::Received(_) => "Received",
                    SponsorEvent::Approved => "Approved",
                    SponsorEvent::Rejected => "Rejected",
                },
            }),
        }
    }

    fn is_terminal(&self) -> bool {
        matches!(self, Self::Done(_) | Self::Failed(_))
    }
}

fn ack_transcript_welcome_digest(welcome: &Transcript) -> [u8; 32] {
    ack_transcript(welcome).digest()
}

// ─── Joiner ─────────────────────────────────────────────────────────────────

/// What the joiner brings to pairing.
#[derive(Debug, Clone)]
pub struct JoinerContext {
    /// Pairing secret it put in its ticket.
    pub secret: PairingSecret,
    /// Account DID this device is signed in as, which `Welcome` must match.
    pub expected_did: String,
    /// Its freshly generated keys.
    pub keys: DeviceKeys,
    /// Requested name.
    pub name: String,
    /// Requested kind.
    pub kind: DeviceKind,
}

/// The joiner's hello and the nonce it committed to, kept secret until the
/// sponsor's challenge arrives.
#[derive(Debug, Clone)]
pub struct CommittedHello {
    transcript: Transcript,
    nonce: Bytes,
}

/// What the joiner's short code covers, kept until the welcome arrives so
/// the welcome can be checked against it.
#[derive(Debug, Clone)]
pub struct ConfirmedChallenge {
    transcript: Transcript,
    root_digest: [u8; 32],
}

/// Joiner-side pairing state.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum Joiner {
    /// Not yet started.
    Start(JoinerContext),
    /// Hello sent; waiting for the sponsor's challenge.
    AwaitingChallenge(JoinerContext, CommittedHello),
    /// Challenge received and code shown; waiting for explicit user approval.
    AwaitingApproval(JoinerContext, ConfirmedChallenge),
    /// Code approved by user; waiting for the sponsor's welcome.
    AwaitingWelcome(JoinerContext, ConfirmedChallenge),
    /// Enrolled.
    Enrolled(Box<LocalIdentity>),
    /// Pairing was abandoned.
    Failed(String),
}

/// Inputs to [`Joiner`].
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum JoinerEvent {
    /// Send the hello.
    Begin,
    /// A message arrived from the sponsor.
    Received(PairingMessage),
    /// The user confirmed the pairing code matches the sponsor's screen.
    Approved,
    /// The user rejected the pairing code.
    Rejected,
}

/// Work [`Joiner`] asks its driver to do.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum JoinerEffect {
    /// Display the short authentication string and ask the user to confirm.
    AskApproval(String),
    /// Send a message to the sponsor.
    Send(PairingMessage),
    /// Persist the new identity, and pin the account's root key.
    StoreIdentity(Box<LocalIdentity>, RootRecord),
}

impl Joiner {
    /// Starts a joiner.
    #[must_use]
    pub fn new(ctx: JoinerContext) -> Self {
        Self::Start(ctx)
    }

    fn on_challenge(
        ctx: JoinerContext,
        hello: &CommittedHello,
        msg: &PairingMessage,
    ) -> Result<(Self, Vec<JoinerEffect>)> {
        match ctx.secret.open_message(PairingRole::Sponsor, 0, msg)? {
            PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
            PairingPayload::Challenge {
                nonce,
                hello_digest,
                did,
                root_digest,
            } => {
                if hello_digest != hello.transcript.digest() {
                    return Err(Error::BadSignature("pairing challenge"));
                }
                if did != ctx.expected_did {
                    return Err(Error::NotAuthorized(format!(
                        "challenge is for {did}, expected {}",
                        ctx.expected_did
                    )));
                }
                let challenge = challenge_transcript(&hello.transcript, &nonce, &did, &root_digest);
                // The sponsor's nonce is now fixed, so ours can be revealed.
                let reveal = ctx.secret.seal_message(
                    PairingRole::Joiner,
                    1,
                    &PairingPayload::Reveal {
                        nonce: hello.nonce.clone(),
                        challenge_digest: challenge.digest(),
                    },
                );
                let transcript = code_transcript(&challenge, &hello.nonce);
                let sas = ctx.secret.sas(&transcript);
                Ok((
                    Self::AwaitingApproval(
                        ctx,
                        ConfirmedChallenge {
                            transcript,
                            root_digest,
                        },
                    ),
                    vec![JoinerEffect::Send(reveal), JoinerEffect::AskApproval(sas)],
                ))
            }
            _ => Err(Error::Protocol("expected challenge".into())),
        }
    }

    fn on_welcome(
        ctx: &JoinerContext,
        confirmed: &ConfirmedChallenge,
        msg: &PairingMessage,
    ) -> Result<(Self, Vec<JoinerEffect>)> {
        let code = &confirmed.transcript;
        match ctx.secret.open_message(PairingRole::Sponsor, 1, msg)? {
            PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
            PairingPayload::Welcome {
                did,
                root,
                cert,
                chain,
                code_digest,
            } => {
                if code_digest != code.digest() {
                    return Err(Error::BadSignature("pairing welcome"));
                }
                if did != ctx.expected_did {
                    return Err(Error::NotAuthorized(format!(
                        "welcome is for {did}, expected {}",
                        ctx.expected_did
                    )));
                }
                // The code the user confirmed covers the sponsor's root, so a
                // welcome carrying any other root is not from that sponsor.
                if root_digest(&did, &root) != confirmed.root_digest {
                    return Err(Error::BadSignature("pairing welcome root"));
                }
                let welcome = welcome_transcript(code, &did, &root, &cert, &chain);

                // Checks the root record, then the chain from it down to the cert.
                let VerifiedDevice { public, .. } = cert::verify_chain(&did, &root, &chain, &cert)?;
                if public != ctx.keys.public() || cert.kind != ctx.kind || cert.name != "Device" {
                    return Err(Error::Protocol("certificate is not for this device".into()));
                }
                let identity = Box::new(LocalIdentity {
                    did,
                    device: ctx.keys.clone(),
                    kind: ctx.kind,
                    name: ctx.name.clone(),
                    account: None,
                });
                let ack = ctx.secret.seal_message(
                    PairingRole::Joiner,
                    2,
                    &PairingPayload::Ack {
                        welcome_digest: ack_transcript_welcome_digest(&welcome),
                    },
                );
                Ok((
                    Self::Enrolled(identity.clone()),
                    vec![
                        JoinerEffect::StoreIdentity(identity, root),
                        JoinerEffect::Send(ack),
                    ],
                ))
            }
            _ => Err(Error::Protocol("expected welcome".into())),
        }
    }
}

impl StateMachine for Joiner {
    type Event = JoinerEvent;
    type Effect = JoinerEffect;

    fn state_name(&self) -> &'static str {
        match self {
            Self::Start(_) => "Start",
            Self::AwaitingChallenge(..) => "AwaitingChallenge",
            Self::AwaitingApproval(..) => "AwaitingApproval",
            Self::AwaitingWelcome(..) => "AwaitingWelcome",
            Self::Enrolled(_) => "Enrolled",
            Self::Failed(_) => "Failed",
        }
    }

    fn handle(self, event: JoinerEvent) -> Result<(Self, Vec<JoinerEffect>)> {
        let state = self.state_name();
        match (self, event) {
            (Self::Start(ctx), JoinerEvent::Begin) => {
                cert::validate_device_name(&ctx.name)?;
                let p = ctx.keys.public();
                let (sign, kem) = (p.sign.to_bytes(), p.kem.to_bytes());
                let nonce = Bytes::from(crate::crypto::random::<32>());
                let commitment = nonce_commitment(&nonce);
                let transcript = hello_transcript(&sign, &kem, &ctx.name, ctx.kind, &commitment);
                let msg = ctx.secret.seal_message(
                    PairingRole::Joiner,
                    0,
                    &PairingPayload::Hello {
                        sign_key: sign,
                        kem_key: kem,
                        name: ctx.name.clone(),
                        kind: ctx.kind,
                        commitment,
                    },
                );
                Ok((
                    Self::AwaitingChallenge(ctx, CommittedHello { transcript, nonce }),
                    vec![JoinerEffect::Send(msg)],
                ))
            }
            (Self::AwaitingChallenge(ctx, hello), JoinerEvent::Received(msg)) => {
                Self::on_challenge(ctx, &hello, &msg)
            }
            (Self::AwaitingApproval(ctx, challenge), JoinerEvent::Approved) => {
                Ok((Self::AwaitingWelcome(ctx, challenge), vec![]))
            }
            (Self::AwaitingApproval(ctx, _), JoinerEvent::Rejected) => {
                let reject = ctx.secret.seal_message(
                    PairingRole::Joiner,
                    2,
                    &PairingPayload::Reject {
                        reason: "rejected by user".into(),
                    },
                );
                Ok((
                    Self::Failed("rejected by user".into()),
                    vec![JoinerEffect::Send(reject)],
                ))
            }
            (Self::AwaitingApproval(ctx, _), JoinerEvent::Received(msg)) => {
                match ctx.secret.open_message(PairingRole::Sponsor, 1, &msg)? {
                    PairingPayload::Reject { reason } => Ok((Self::Failed(reason), vec![])),
                    _ => Err(Error::InvalidTransition {
                        state,
                        event: "Received",
                    }),
                }
            }
            (Self::AwaitingWelcome(ctx, challenge), JoinerEvent::Received(msg)) => {
                Self::on_welcome(&ctx, &challenge, &msg)
            }
            (_, ev) => Err(Error::InvalidTransition {
                state,
                event: match ev {
                    JoinerEvent::Begin => "Begin",
                    JoinerEvent::Received(_) => "Received",
                    JoinerEvent::Approved => "Approved",
                    JoinerEvent::Rejected => "Rejected",
                },
            }),
        }
    }

    fn is_terminal(&self) -> bool {
        matches!(self, Self::Enrolled(_) | Self::Failed(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(kind: DeviceKind) -> (Sponsor, Joiner) {
        let account = AccountKeys::generate();
        setup_with(
            kind,
            Certifier::Root(account.clone()),
            cert::sign_root("did:plc:alice", &account, 1),
        )
    }

    fn setup_with(kind: DeviceKind, certifier: Certifier, root: RootRecord) -> (Sponsor, Joiner) {
        let secret = PairingSecret::generate();
        let sponsor = Sponsor::new(SponsorContext {
            secret: secret.clone(),
            did: "did:plc:alice".into(),
            certifier,
            root,
            now: 2,
        });
        let joiner = Joiner::new(JoinerContext {
            secret,
            expected_did: "did:plc:alice".into(),
            keys: DeviceKeys::generate(),
            name: "phone".into(),
            kind,
        });
        (sponsor, joiner)
    }

    fn sent_j(effects: &[JoinerEffect]) -> PairingMessage {
        effects
            .iter()
            .find_map(|e| match e {
                JoinerEffect::Send(m) => Some(m.clone()),
                _ => None,
            })
            .expect("joiner sent a message")
    }

    fn sent_s(effects: &[SponsorEffect]) -> PairingMessage {
        effects
            .iter()
            .find_map(|e| match e {
                SponsorEffect::Send(m) => Some(m.clone()),
                _ => None,
            })
            .expect("sponsor sent a message")
    }

    #[test]
    fn pairs_and_both_sides_show_the_same_code() {
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx))).unwrap();
        assert!(
            !sfx.iter()
                .any(|e| matches!(e, SponsorEffect::AskApproval(_))),
            "no code before the joiner reveals its nonce"
        );
        let (joiner, jfx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx))).unwrap();
        let JoinerEffect::AskApproval(code) = &jfx[1] else {
            panic!("expected approval prompt")
        };
        let (sponsor, sfx) = sponsor
            .handle(SponsorEvent::Received(sent_j(&jfx)))
            .unwrap();
        let SponsorEffect::AskApproval(pending) = &sfx[0] else {
            panic!("expected approval prompt")
        };
        assert_eq!(&pending.sas, code);
        assert_eq!(code.len(), 9);
        let (joiner, _) = joiner.handle(JoinerEvent::Approved).unwrap();

        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Approved).unwrap();
        assert!(matches!(&sfx[0], SponsorEffect::PublishDevice(cert) if cert.name == "Device"));
        let (joiner, jfx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx))).unwrap();
        let Joiner::Enrolled(identity) = &joiner else {
            panic!("joiner not enrolled")
        };
        assert_eq!(identity.name, "phone");
        assert!(identity.account.is_none(), "no account keys cross the wire");
        let (sponsor, sfx) = sponsor
            .handle(SponsorEvent::Received(sent_j(&jfx)))
            .unwrap();
        assert!(sponsor.is_terminal());
        assert!(matches!(sfx[0], SponsorEffect::WrapVaultKeys(_)));
    }

    /// Runs pairing through SAS confirmation to the joiner's handling of the welcome.
    fn run_to_welcome(sponsor: Sponsor, joiner: Joiner) -> Result<(Joiner, Vec<JoinerEffect>)> {
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin)?;
        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx)))?;
        let (joiner, fx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx)))?;
        let (sponsor, _) = sponsor.handle(SponsorEvent::Received(sent_j(&fx)))?;
        let (joiner, _) = joiner.handle(JoinerEvent::Approved)?;
        let (_, sfx) = sponsor.handle(SponsorEvent::Approved)?;
        joiner.handle(JoinerEvent::Received(sent_s(&sfx)))
    }

    #[test]
    fn a_device_vouches_and_the_joiner_checks_its_chain() {
        let account = AccountKeys::generate();
        let root = cert::sign_root("did:plc:alice", &account, 1);
        let laptop = DeviceKeys::generate();
        let laptop_cert = cert::certify_device(
            "did:plc:alice",
            account.root(),
            &laptop.public(),
            "laptop",
            DeviceKind::Full,
            1,
        )
        .unwrap();
        let vouching = Certifier::Device {
            keys: laptop.clone(),
            chain: vec![laptop_cert],
        };
        let (sponsor, joiner) = setup_with(DeviceKind::Full, vouching, root.clone());
        let (joiner, fx) = run_to_welcome(sponsor, joiner).unwrap();
        assert!(matches!(joiner, Joiner::Enrolled(_)));
        assert!(matches!(fx[0], JoinerEffect::StoreIdentity(..)));

        // A sponsor that leaves out its own certificate, or vouches with a
        // device the root never certified, is refused.
        let broken = Certifier::Device {
            keys: laptop,
            chain: vec![],
        };
        let (sponsor, joiner) = setup_with(DeviceKind::Full, broken, root.clone());
        assert!(run_to_welcome(sponsor, joiner).is_err());
        let stranger = DeviceKeys::generate();
        let stranger_cert = cert::vouch_for_device(
            "did:plc:alice",
            &VerifyingKey::from_bytes(&root.root_key).unwrap(),
            &stranger,
            &stranger.public(),
            "self",
            DeviceKind::Full,
            1,
        )
        .unwrap();
        let forged = Certifier::Device {
            keys: stranger,
            chain: vec![stranger_cert],
        };
        let (sponsor, joiner) = setup_with(DeviceKind::Full, forged, root);
        assert!(run_to_welcome(sponsor, joiner).is_err());
    }

    #[test]
    fn wrong_secret_is_refused() {
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let Joiner::Start(mut ctx) = joiner else {
            unreachable!()
        };
        ctx.secret = PairingSecret::generate();
        let (_, fx) = Joiner::new(ctx).handle(JoinerEvent::Begin).unwrap();
        assert!(matches!(
            sponsor.handle(SponsorEvent::Received(sent_j(&fx))),
            Err(Error::Decrypt(_))
        ));
    }

    #[test]
    fn the_code_depends_on_the_sponsors_challenge() {
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let hello = sent_j(&fx);
        let codes: std::collections::BTreeSet<String> = (0..4)
            .map(|_| {
                let (_, sfx) = sponsor
                    .clone()
                    .handle(SponsorEvent::Received(hello.clone()))
                    .unwrap();
                let (_, jfx) = joiner
                    .clone()
                    .handle(JoinerEvent::Received(sent_s(&sfx)))
                    .unwrap();
                let JoinerEffect::AskApproval(code) = &jfx[1] else {
                    unreachable!()
                };
                code.clone()
            })
            .collect();
        assert!(codes.len() > 1, "the same hello must not fix the code");
    }

    /// Seals the challenge someone holding the ticket would send the joiner
    /// in place of the real sponsor, with a nonce of their choosing.
    fn chosen_challenge(
        secret: &PairingSecret,
        hello: &PairingMessage,
        nonce: [u8; 32],
    ) -> PairingMessage {
        let PairingPayload::Hello {
            sign_key,
            kem_key,
            name,
            kind,
            commitment,
        } = secret.open_message(PairingRole::Joiner, 0, hello).unwrap()
        else {
            panic!("expected hello")
        };
        let hello = hello_transcript(&sign_key, &kem_key, &name, kind, &commitment);
        secret.seal_message(
            PairingRole::Sponsor,
            0,
            &PairingPayload::Challenge {
                nonce: Bytes::from(nonce),
                hello_digest: hello.digest(),
                did: "did:plc:alice".into(),
                root_digest: [7; 32],
            },
        )
    }

    #[test]
    fn whoever_sends_the_challenge_cannot_choose_the_joiners_code() {
        // The same hello answered twice with the same chosen nonce: if the
        // code depended only on what the sender of the challenge controls,
        // it could grind that nonce until the joiner shows a code of its
        // choosing. The joiner's committed nonce keeps the code out of reach.
        let (_, joiner) = setup(DeviceKind::Full);
        let Joiner::Start(ctx) = &joiner else {
            unreachable!()
        };
        let secret = ctx.secret.clone();
        let codes: std::collections::BTreeSet<String> = (0..4)
            .map(|_| {
                let (joiner, fx) = joiner.clone().handle(JoinerEvent::Begin).unwrap();
                let challenge = chosen_challenge(&secret, &sent_j(&fx), [9; 32]);
                let (_, jfx) = joiner.handle(JoinerEvent::Received(challenge)).unwrap();
                let JoinerEffect::AskApproval(code) = &jfx[1] else {
                    unreachable!()
                };
                code.clone()
            })
            .collect();
        assert!(codes.len() > 1, "the challenge alone must not fix the code");
    }

    #[test]
    fn a_reveal_that_does_not_open_the_hellos_commitment_is_refused() {
        // A joiner that could pick its nonce after seeing the sponsor's
        // could grind the sponsor's code instead.
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let Joiner::Start(ctx) = &joiner else {
            unreachable!()
        };
        let secret = ctx.secret.clone();
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx))).unwrap();
        let (_, jfx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx))).unwrap();
        let PairingPayload::Reveal {
            challenge_digest, ..
        } = secret
            .open_message(PairingRole::Joiner, 1, &sent_j(&jfx))
            .unwrap()
        else {
            panic!("expected reveal")
        };
        let ground = secret.seal_message(
            PairingRole::Joiner,
            1,
            &PairingPayload::Reveal {
                nonce: Bytes::from([3u8; 32]),
                challenge_digest,
            },
        );
        assert!(matches!(
            sponsor.handle(SponsorEvent::Received(ground)),
            Err(Error::BadSignature("pairing reveal commitment"))
        ));
    }

    #[test]
    fn a_tampered_message_is_refused() {
        let (sponsor, joiner) = setup(DeviceKind::Machine);
        let (_, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let mut msg = sent_j(&fx);
        msg.ct.0[0] ^= 1;
        assert!(matches!(
            sponsor.handle(SponsorEvent::Received(msg)),
            Err(Error::Decrypt(_))
        ));
    }

    #[test]
    fn welcome_is_refused_before_joiner_approval_and_on_wrong_did() {
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx))).unwrap();
        let (joiner, jfx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx))).unwrap();
        let (sponsor, _) = sponsor
            .handle(SponsorEvent::Received(sent_j(&jfx)))
            .unwrap();
        let (_, wfx) = sponsor.handle(SponsorEvent::Approved).unwrap();
        let welcome = sent_s(&wfx);

        // Welcome arriving while still in AwaitingApproval is refused.
        assert!(matches!(
            joiner.clone().handle(JoinerEvent::Received(welcome)),
            Err(Error::InvalidTransition {
                state: "AwaitingApproval",
                event: "Received"
            })
        ));

        // Joiner rejecting emits an encrypted Reject and does not enrol.
        let (failed, rfx) = joiner.handle(JoinerEvent::Rejected).unwrap();
        assert!(matches!(failed, Joiner::Failed(_)));
        assert!(matches!(rfx[0], JoinerEffect::Send(_)));

        // Wrong expected_did refuses Welcome before storing identity.
        let account = AccountKeys::generate();
        let secret = PairingSecret::generate();
        let sponsor = Sponsor::new(SponsorContext {
            secret: secret.clone(),
            did: "did:plc:mallory".into(),
            certifier: Certifier::Root(account.clone()),
            root: cert::sign_root("did:plc:mallory", &account, 1),
            now: 2,
        });
        let joiner = Joiner::new(JoinerContext {
            secret,
            expected_did: "did:plc:alice".into(),
            keys: DeviceKeys::generate(),
            name: "phone".into(),
            kind: DeviceKind::Full,
        });
        assert!(matches!(
            run_to_welcome(sponsor, joiner),
            Err(Error::NotAuthorized(_))
        ));
    }

    #[test]
    fn pairing_messages_hide_device_name_and_authenticate_reject() {
        let secret = PairingSecret::generate();
        let secret_device_name = "Alice Secret Work Laptop";
        let joiner = Joiner::new(JoinerContext {
            secret: secret.clone(),
            expected_did: "did:plc:alice".into(),
            keys: DeviceKeys::generate(),
            name: secret_device_name.into(),
            kind: DeviceKind::Full,
        });
        let (_, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let wire = serde_json::to_string(&sent_j(&fx)).unwrap();
        assert!(!wire.contains(secret_device_name));
        assert!(!wire.contains("full"));

        // Unauthenticated/forged Reject phishing is refused.
        let attacker_secret = PairingSecret::generate();
        let forged_reject = attacker_secret.seal_message(
            PairingRole::Sponsor,
            0,
            &PairingPayload::Reject {
                reason: "visit https://evil.example".into(),
            },
        );
        let (joiner, _) = Joiner::new(JoinerContext {
            secret: secret.clone(),
            expected_did: "did:plc:alice".into(),
            keys: DeviceKeys::generate(),
            name: "phone".into(),
            kind: DeviceKind::Full,
        })
        .handle(JoinerEvent::Begin)
        .unwrap();
        assert!(matches!(
            joiner.handle(JoinerEvent::Received(forged_reject)),
            Err(Error::Decrypt(_))
        ));

        // Reflection / sequence replay across roles or seq numbers is refused.
        let joiner_hello = sent_j(&fx);
        assert!(matches!(
            secret.open_message(PairingRole::Sponsor, 0, &joiner_hello),
            Err(Error::Decrypt(_))
        ));
        assert!(matches!(
            secret.open_message(PairingRole::Joiner, 1, &joiner_hello),
            Err(Error::Decrypt(_))
        ));
    }

    #[test]
    fn a_welcome_with_a_root_the_code_did_not_cover_is_refused() {
        // Someone holding the ticket relays the real hello and challenge, so
        // both screens show the same code, then swaps in a welcome that
        // carries their own root and certifies the joiner's real keys.
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let Joiner::Start(ctx) = &joiner else {
            unreachable!()
        };
        let (secret, joiner_public) = (ctx.secret.clone(), ctx.keys.public());
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let (_, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx))).unwrap();
        let challenge = sent_s(&sfx);
        let PairingPayload::Challenge { .. } = secret
            .open_message(PairingRole::Sponsor, 0, &challenge)
            .unwrap()
        else {
            panic!("expected challenge")
        };
        let (joiner, _) = joiner.handle(JoinerEvent::Received(challenge)).unwrap();
        let (joiner, _) = joiner.handle(JoinerEvent::Approved).unwrap();
        let Joiner::AwaitingWelcome(_, confirmed) = &joiner else {
            panic!("joiner not waiting for the welcome")
        };

        let attacker = AccountKeys::generate();
        let attacker_root = cert::sign_root("did:plc:alice", &attacker, 1);
        let cert = cert::certify_device(
            "did:plc:alice",
            attacker.root(),
            &joiner_public,
            "Device",
            DeviceKind::Full,
            2,
        )
        .unwrap();
        let forged = secret.seal_message(
            PairingRole::Sponsor,
            1,
            &PairingPayload::Welcome {
                did: "did:plc:alice".into(),
                root: attacker_root,
                cert,
                chain: vec![],
                code_digest: confirmed.transcript.digest(),
            },
        );
        assert!(matches!(
            joiner.handle(JoinerEvent::Received(forged)),
            Err(Error::BadSignature("pairing welcome root"))
        ));
    }

    #[test]
    fn a_challenge_for_another_account_is_refused() {
        let account = AccountKeys::generate();
        let secret = PairingSecret::generate();
        let sponsor = Sponsor::new(SponsorContext {
            secret: secret.clone(),
            did: "did:plc:mallory".into(),
            certifier: Certifier::Root(account.clone()),
            root: cert::sign_root("did:plc:mallory", &account, 1),
            now: 2,
        });
        let joiner = Joiner::new(JoinerContext {
            secret,
            expected_did: "did:plc:alice".into(),
            keys: DeviceKeys::generate(),
            name: "phone".into(),
            kind: DeviceKind::Full,
        });
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let (_, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx))).unwrap();
        assert!(matches!(
            joiner.handle(JoinerEvent::Received(sent_s(&sfx))),
            Err(Error::NotAuthorized(_))
        ));
    }

    #[test]
    fn rejects_overlong_device_name_in_pairing() {
        let secret = PairingSecret::generate();
        let joiner = Joiner::new(JoinerContext {
            secret,
            expected_did: "did:plc:alice".into(),
            keys: DeviceKeys::generate(),
            name: "x".repeat(129),
            kind: DeviceKind::Full,
        });
        assert!(joiner.handle(JoinerEvent::Begin).is_err());
    }
}
