//! Device pairing as two state machines: the [`Sponsor`] (an enrolled full
//! device) and the [`Joiner`] (the new device).
//!
//! The sponsor certifies the joiner with its own device key, vouching for
//! it ([`Certifier::Device`]), or with the root key when the user entered
//! the recovery kit ([`Certifier::Root`]). A vouched certificate counts only
//! while every device above it is unrevoked, so the welcome carries the
//! sponsor's own chain for the joiner to check.
//!
//! One device shows a ticket holding a random 256-bit pairing secret, and the
//! other scans or pastes it; either side can show it. The devices then meet
//! in a private mailbox on their account's PDS, named by a value derived
//! from the secret ([`PairingSecret::session_id`]). The secret never crosses
//! the network: it keys an HMAC-SHA256 over every message, so neither the
//! PDS nor anyone else without the ticket can take part. The PDS only moves
//! messages, and the account keys never travel.
//!
//! The ticket can leak (a photographed QR code, shell history), so the user
//! also compares an 8-digit code on both screens. The code mixes in a random
//! challenge the sponsor picks only after the hello is fixed, so someone who
//! holds the ticket cannot grind key pairs until their code matches.
//!
//! ```text
//! Joiner                                     Sponsor
//!   │ Hello{device keys, name, kind} ─────────▶ │ verify MAC
//!   │ ◀──────────────────────── Challenge{nonce} │ show code, ask user
//!   │ show code                                  │ approve: certify
//!   │ ◀───────────── Welcome{cert, chain, root}  │
//!   │ verify, store identity                     │
//!   │ Ack ──────────────────────────────────────▶ │ wrap vault keys to device
//! ```
//!
//! No account keys cross the wire: the new device holds only its own keys.

use hkdf::Hkdf;
use hmac::{Hmac, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::cert::{self, VerifiedDevice};
use crate::crypto::{KemPublicKey, VerifyingKey};
use crate::encoding::{Bytes, Transcript};
use crate::fsm::StateMachine;
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::records::{DeviceRecord, RootRecord};
use crate::{Error, Result};

/// Digits in the short authentication string.
pub const SAS_DIGITS: u32 = 8;

/// Messages exchanged during pairing.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PairingMessage {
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
        /// HMAC under the pairing secret.
        mac: Bytes,
    },
    /// Sponsor → joiner: a fresh nonce mixed into the short code.
    Challenge {
        /// 32 random bytes.
        nonce: Bytes,
        /// HMAC under the pairing secret.
        mac: Bytes,
    },
    /// Sponsor → joiner: the certificate.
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
        /// HMAC under the pairing secret.
        mac: Bytes,
    },
    /// Joiner → sponsor: enrollment complete.
    Ack {
        /// HMAC under the pairing secret.
        mac: Bytes,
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

/// One pairing message as left in the session's mailbox. Everything here
/// is untrusted: only the message's MAC is.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairingPost {
    /// The side that says it sent it.
    pub from: PairingRole,
    /// Position among that side's messages, from 0.
    pub seq: u32,
    /// The message.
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

    fn mac_key(&self) -> Zeroizing<[u8; 32]> {
        let hk = Hkdf::<Sha256>::new(None, self.0.as_ref());
        let mut k = Zeroizing::new([0u8; 32]);
        hk.expand(b"dern/v1/pairing-mac", k.as_mut())
            .expect("valid length");
        k
    }

    fn mac(&self, t: &Transcript) -> Bytes {
        let mut m =
            Hmac::<Sha256>::new_from_slice(self.mac_key().as_ref()).expect("any key length");
        m.update(t.as_bytes());
        Bytes(m.finalize().into_bytes().to_vec())
    }

    fn check(&self, t: &Transcript, mac: &Bytes) -> Result<()> {
        let mut m =
            Hmac::<Sha256>::new_from_slice(self.mac_key().as_ref()).expect("any key length");
        m.update(t.as_bytes());
        m.verify_slice(mac.as_slice())
            .map_err(|_| Error::BadSignature("pairing message"))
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

fn hello_transcript(sign: &Bytes, kem: &Bytes, name: &str, kind: DeviceKind) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-hello");
    t.append("signKey", sign.as_slice())
        .append("kemKey", kem.as_slice())
        .append_str("name", name)
        .append_str("kind", kind.as_str());
    t
}

fn challenge_transcript(hello: &Transcript, nonce: &Bytes) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-challenge");
    t.append("hello", &hello.digest())
        .append("nonce", nonce.as_slice());
    t
}

fn welcome_transcript(
    challenge: &Transcript,
    did: &str,
    root: &RootRecord,
    cert: &DeviceRecord,
    chain: &[DeviceRecord],
) -> Transcript {
    let mut t = Transcript::new("dern/v1/pair-welcome");
    t.append("challenge", &challenge.digest())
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
    /// The account keys, derived from the recovery kit.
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

/// Sponsor-side pairing state.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum Sponsor {
    /// Waiting for the joiner's hello.
    AwaitingHello(SponsorContext),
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

    fn on_hello(ctx: SponsorContext, msg: PairingMessage) -> Result<(Self, Vec<SponsorEffect>)> {
        let PairingMessage::Hello {
            sign_key,
            kem_key,
            name,
            kind,
            mac,
        } = msg
        else {
            return Err(Error::Protocol("expected hello".into()));
        };
        let hello = hello_transcript(&sign_key, &kem_key, &name, kind);
        ctx.secret.check(&hello, &mac)?;
        let sign = VerifyingKey::from_bytes(&sign_key)?;
        let kem = KemPublicKey::from_bytes(&kem_key)?;
        let nonce = Bytes::from(crate::crypto::random::<32>());
        let challenge = challenge_transcript(&hello, &nonce);
        let pending = PendingDevice {
            public: DevicePublic {
                id: DeviceId::of(&sign, &kem),
                sign,
                kem,
            },
            name,
            kind,
            sas: ctx.secret.sas(&challenge),
        };
        let msg = PairingMessage::Challenge {
            nonce,
            mac: ctx.secret.mac(&challenge),
        };
        Ok((
            Self::AwaitingApproval(ctx, pending.clone(), challenge),
            vec![
                SponsorEffect::Send(msg),
                SponsorEffect::AskApproval(pending),
            ],
        ))
    }

    fn on_approved(
        ctx: SponsorContext,
        pending: PendingDevice,
        challenge: &Transcript,
    ) -> (Self, Vec<SponsorEffect>) {
        let (cert, chain) = match &ctx.certifier {
            Certifier::Root(account) => (
                cert::certify_device(
                    &ctx.did,
                    account.root(),
                    &pending.public,
                    &pending.name,
                    pending.kind,
                    ctx.now,
                ),
                vec![],
            ),
            Certifier::Device { keys, chain } => (
                cert::vouch_for_device(
                    &ctx.did,
                    keys,
                    &pending.public,
                    &pending.name,
                    pending.kind,
                    ctx.now,
                ),
                chain.clone(),
            ),
        };
        let welcome = welcome_transcript(challenge, &ctx.did, &ctx.root, &cert, &chain);
        let msg = PairingMessage::Welcome {
            did: ctx.did.clone(),
            root: ctx.root.clone(),
            cert: cert.clone(),
            chain,
            mac: ctx.secret.mac(&welcome),
        };
        (
            Self::AwaitingAck(ctx, pending, welcome),
            vec![SponsorEffect::PublishDevice(cert), SponsorEffect::Send(msg)],
        )
    }
}

impl StateMachine for Sponsor {
    type Event = SponsorEvent;
    type Effect = SponsorEffect;

    fn state_name(&self) -> &'static str {
        match self {
            Self::AwaitingHello(_) => "AwaitingHello",
            Self::AwaitingApproval(..) => "AwaitingApproval",
            Self::AwaitingAck(..) => "AwaitingAck",
            Self::Done(_) => "Done",
            Self::Failed(_) => "Failed",
        }
    }

    fn handle(self, event: SponsorEvent) -> Result<(Self, Vec<SponsorEffect>)> {
        let state = self.state_name();
        match (self, event) {
            (_, SponsorEvent::Received(PairingMessage::Reject { reason })) => {
                Ok((Self::Failed(reason), vec![]))
            }
            (Self::AwaitingHello(ctx), SponsorEvent::Received(msg)) => Self::on_hello(ctx, msg),
            (Self::AwaitingApproval(ctx, pending, challenge), SponsorEvent::Approved) => {
                Ok(Self::on_approved(ctx, pending, &challenge))
            }
            (Self::AwaitingApproval(..), SponsorEvent::Rejected) => Ok((
                Self::Failed("rejected by user".into()),
                vec![SponsorEffect::Send(PairingMessage::Reject {
                    reason: "rejected by user".into(),
                })],
            )),
            (
                Self::AwaitingAck(ctx, pending, welcome),
                SponsorEvent::Received(PairingMessage::Ack { mac }),
            ) => {
                ctx.secret.check(&ack_transcript(&welcome), &mac)?;
                let effect = SponsorEffect::WrapVaultKeys(pending.public.clone());
                Ok((Self::Done(pending), vec![effect]))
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

// ─── Joiner ─────────────────────────────────────────────────────────────────

/// What the joiner brings to pairing.
#[derive(Debug, Clone)]
pub struct JoinerContext {
    /// Pairing secret it put in its ticket.
    pub secret: PairingSecret,
    /// Its freshly generated keys.
    pub keys: DeviceKeys,
    /// Requested name.
    pub name: String,
    /// Requested kind.
    pub kind: DeviceKind,
}

/// Joiner-side pairing state.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum Joiner {
    /// Not yet started.
    Start(JoinerContext),
    /// Hello sent; waiting for the sponsor's challenge.
    AwaitingChallenge(JoinerContext, Transcript),
    /// Code shown; waiting for the welcome.
    AwaitingWelcome(JoinerContext, Transcript),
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
}

/// Work [`Joiner`] asks its driver to do.
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
#[derive(Debug, Clone)]
pub enum JoinerEffect {
    /// Display the short authentication string.
    ShowSas(String),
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

    fn on_welcome(
        ctx: &JoinerContext,
        challenge: &Transcript,
        msg: PairingMessage,
    ) -> Result<(Self, Vec<JoinerEffect>)> {
        let PairingMessage::Welcome {
            did,
            root,
            cert,
            chain,
            mac,
        } = msg
        else {
            return Err(Error::Protocol("expected welcome".into()));
        };
        let welcome = welcome_transcript(challenge, &did, &root, &cert, &chain);
        ctx.secret.check(&welcome, &mac)?;

        // Checks the root record, then the chain from it down to the cert.
        let VerifiedDevice { public, .. } = cert::verify_chain(&did, &root, &chain, &cert)?;
        if public != ctx.keys.public() || cert.kind != ctx.kind || cert.name != ctx.name {
            return Err(Error::Protocol("certificate is not for this device".into()));
        }
        let identity = Box::new(LocalIdentity {
            did,
            device: ctx.keys.clone(),
            kind: ctx.kind,
            name: ctx.name.clone(),
            account: None,
        });
        let ack = PairingMessage::Ack {
            mac: ctx.secret.mac(&ack_transcript(&welcome)),
        };
        Ok((
            Self::Enrolled(identity.clone()),
            vec![
                JoinerEffect::StoreIdentity(identity, root),
                JoinerEffect::Send(ack),
            ],
        ))
    }
}

impl StateMachine for Joiner {
    type Event = JoinerEvent;
    type Effect = JoinerEffect;

    fn state_name(&self) -> &'static str {
        match self {
            Self::Start(_) => "Start",
            Self::AwaitingChallenge(..) => "AwaitingChallenge",
            Self::AwaitingWelcome(..) => "AwaitingWelcome",
            Self::Enrolled(_) => "Enrolled",
            Self::Failed(_) => "Failed",
        }
    }

    fn handle(self, event: JoinerEvent) -> Result<(Self, Vec<JoinerEffect>)> {
        let state = self.state_name();
        match (self, event) {
            (_, JoinerEvent::Received(PairingMessage::Reject { reason })) => {
                Ok((Self::Failed(reason), vec![]))
            }
            (Self::Start(ctx), JoinerEvent::Begin) => {
                let p = ctx.keys.public();
                let (sign, kem) = (p.sign.to_bytes(), p.kem.to_bytes());
                let hello = hello_transcript(&sign, &kem, &ctx.name, ctx.kind);
                let msg = PairingMessage::Hello {
                    sign_key: sign,
                    kem_key: kem,
                    name: ctx.name.clone(),
                    kind: ctx.kind,
                    mac: ctx.secret.mac(&hello),
                };
                Ok((
                    Self::AwaitingChallenge(ctx, hello),
                    vec![JoinerEffect::Send(msg)],
                ))
            }
            (
                Self::AwaitingChallenge(ctx, hello),
                JoinerEvent::Received(PairingMessage::Challenge { nonce, mac }),
            ) => {
                let challenge = challenge_transcript(&hello, &nonce);
                ctx.secret.check(&challenge, &mac)?;
                let sas = ctx.secret.sas(&challenge);
                Ok((
                    Self::AwaitingWelcome(ctx, challenge),
                    vec![JoinerEffect::ShowSas(sas)],
                ))
            }
            (Self::AwaitingWelcome(ctx, challenge), JoinerEvent::Received(msg)) => {
                Self::on_welcome(&ctx, &challenge, msg)
            }
            (_, ev) => Err(Error::InvalidTransition {
                state,
                event: match ev {
                    JoinerEvent::Begin => "Begin",
                    JoinerEvent::Received(_) => "Received",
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
            cert::sign_root("did:alice", &account, 1),
        )
    }

    fn setup_with(kind: DeviceKind, certifier: Certifier, root: RootRecord) -> (Sponsor, Joiner) {
        let secret = PairingSecret::generate();
        let sponsor = Sponsor::new(SponsorContext {
            secret: secret.clone(),
            did: "did:alice".into(),
            certifier,
            root,
            now: 2,
        });
        let joiner = Joiner::new(JoinerContext {
            secret,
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
        let SponsorEffect::AskApproval(pending) = &sfx[1] else {
            panic!("expected approval prompt")
        };
        let (joiner, jfx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx))).unwrap();
        let JoinerEffect::ShowSas(code) = &jfx[0] else {
            panic!("expected code")
        };
        assert_eq!(&pending.sas, code);
        assert_eq!(code.len(), 9);

        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Approved).unwrap();
        let (joiner, jfx) = joiner.handle(JoinerEvent::Received(sent_s(&sfx))).unwrap();
        let Joiner::Enrolled(identity) = &joiner else {
            panic!("joiner not enrolled")
        };
        assert!(identity.account.is_none(), "no account keys cross the wire");
        let (sponsor, sfx) = sponsor
            .handle(SponsorEvent::Received(sent_j(&jfx)))
            .unwrap();
        assert!(sponsor.is_terminal());
        assert!(matches!(sfx[0], SponsorEffect::WrapVaultKeys(_)));
    }

    /// Runs pairing to the joiner's handling of the welcome.
    fn run_to_welcome(sponsor: Sponsor, joiner: Joiner) -> Result<(Joiner, Vec<JoinerEffect>)> {
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin)?;
        let (sponsor, sfx) = sponsor.handle(SponsorEvent::Received(sent_j(&fx)))?;
        let (joiner, _) = joiner.handle(JoinerEvent::Received(sent_s(&sfx)))?;
        let (_, sfx) = sponsor.handle(SponsorEvent::Approved)?;
        joiner.handle(JoinerEvent::Received(sent_s(&sfx)))
    }

    #[test]
    fn a_device_vouches_and_the_joiner_checks_its_chain() {
        let account = AccountKeys::generate();
        let root = cert::sign_root("did:alice", &account, 1);
        let laptop = DeviceKeys::generate();
        let laptop_cert = cert::certify_device(
            "did:alice",
            account.root(),
            &laptop.public(),
            "laptop",
            DeviceKind::Full,
            1,
        );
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
            "did:alice",
            &stranger,
            &stranger.public(),
            "self",
            DeviceKind::Full,
            1,
        );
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
            Err(Error::BadSignature(_))
        ));
    }

    #[test]
    fn the_code_depends_on_the_sponsors_challenge() {
        let (sponsor, joiner) = setup(DeviceKind::Full);
        let (_, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let hello = sent_j(&fx);
        let codes: std::collections::BTreeSet<String> = (0..4)
            .map(|_| {
                let (_, sfx) = sponsor
                    .clone()
                    .handle(SponsorEvent::Received(hello.clone()))
                    .unwrap();
                let SponsorEffect::AskApproval(p) = &sfx[1] else {
                    unreachable!()
                };
                p.sas.clone()
            })
            .collect();
        assert!(codes.len() > 1, "the same hello must not fix the code");
    }

    #[test]
    fn a_tampered_kind_is_refused() {
        let (sponsor, joiner) = setup(DeviceKind::Machine);
        let (_, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let PairingMessage::Hello {
            sign_key,
            kem_key,
            name,
            mac,
            ..
        } = sent_j(&fx)
        else {
            unreachable!()
        };
        let upgraded = PairingMessage::Hello {
            sign_key,
            kem_key,
            name,
            kind: DeviceKind::Full,
            mac,
        };
        assert!(sponsor.handle(SponsorEvent::Received(upgraded)).is_err());
    }
}
