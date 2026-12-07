//! Device pairing as two state machines: the [`Sponsor`] (an enrolled full
//! device) and the [`Joiner`] (the new device).
//!
//! The joiner shows a ticket (as a QR code or text) containing its transport
//! address and a random 256-bit pairing secret. The secret never crosses the
//! network: it keys an HMAC-SHA256 over every message, so neither the
//! transport nor anyone who can intercept it can impersonate either side.
//! That keeps pairing post-quantum secure even though iroh identifies peers
//! by Ed25519 keys: iroh only moves bytes here.
//!
//! ```text
//! Joiner                                  Sponsor
//!   │ Hello{device keys, name}  ──────────▶ │ verify MAC, show SAS, ask user
//!   │                                       │ approve: certify with root key
//!   │ ◀────────── Welcome{cert, root, account keys sealed to joiner}
//!   │ verify, store identity                │
//!   │ Ack ──────────────────────────────────▶ │ wrap vault keys to new device
//! ```

use hkdf::Hkdf;
use hmac::{Hmac, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::cert::{self, VerifiedDevice};
use crate::crypto::{KemPublicKey, Sealed, VerifyingKey};
use crate::encoding::{Bytes, Transcript};
use crate::fsm::StateMachine;
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::records::{DeviceRecord, RootRecord};
use crate::{Error, Result};

/// Messages exchanged during pairing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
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
    /// Sponsor → joiner: the certificate and, for full devices, the account keys.
    #[serde(rename_all = "camelCase")]
    Welcome {
        /// Account DID.
        did: String,
        /// The account's root record.
        root: RootRecord,
        /// The new device's certificate.
        cert: DeviceRecord,
        /// Account keys sealed to the new device, for full devices.
        account_enc: Option<Bytes>,
        /// Ciphertext of the account keys.
        account_ct: Option<Bytes>,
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

    fn mac_key(&self) -> [u8; 32] {
        let hk = Hkdf::<Sha256>::new(None, self.0.as_ref());
        let mut k = [0u8; 32];
        hk.expand(b"kist/v1/pairing-mac", &mut k)
            .expect("valid length");
        k
    }

    fn mac(&self, t: &Transcript) -> Bytes {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.mac_key()).expect("any key length");
        m.update(t.as_bytes());
        Bytes(m.finalize().into_bytes().to_vec())
    }

    fn check(&self, t: &Transcript, mac: &Bytes) -> Result<()> {
        let mut m = Hmac::<Sha256>::new_from_slice(&self.mac_key()).expect("any key length");
        m.update(t.as_bytes());
        m.verify_slice(mac.as_slice())
            .map_err(|_| Error::BadSignature("pairing message"))
    }

    /// Six-digit short authentication string both screens display.
    fn sas(&self, hello: &Transcript) -> String {
        let hk = Hkdf::<Sha256>::new(Some(&hello.digest()), self.0.as_ref());
        let mut out = [0u8; 4];
        hk.expand(b"kist/v1/pairing-sas", &mut out)
            .expect("valid length");
        format!("{:06}", u32::from_be_bytes(out) % 1_000_000)
    }
}

impl std::fmt::Debug for PairingSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingSecret(..)")
    }
}

fn hello_transcript(sign: &Bytes, kem: &Bytes, name: &str, kind: DeviceKind) -> Transcript {
    let mut t = Transcript::new("kist/v1/pair-hello");
    t.append("signKey", sign.as_slice())
        .append("kemKey", kem.as_slice())
        .append_str("name", name)
        .append_str("kind", kind.as_str());
    t
}

fn account_context(hello: &Transcript) -> Vec<u8> {
    let mut t = Transcript::new("kist/v1/pair-account");
    t.append("hello", &hello.digest());
    t.as_bytes().to_vec()
}

fn welcome_transcript(
    hello: &Transcript,
    did: &str,
    root: &RootRecord,
    cert: &DeviceRecord,
    enc: Option<&Bytes>,
    ct: Option<&Bytes>,
) -> Transcript {
    let mut t = Transcript::new("kist/v1/pair-welcome");
    t.append("hello", &hello.digest())
        .append_str("did", did)
        .append("root", &root.transcript(did).digest())
        .append("rootSig", root.sig.as_slice())
        .append("cert", &cert.transcript(did).digest())
        .append("certSig", cert.sig.as_slice())
        .append_opt("accountEnc", enc.map(Bytes::as_slice))
        .append_opt("accountCt", ct.map(Bytes::as_slice));
    t
}

fn ack_transcript(welcome: &Transcript) -> Transcript {
    let mut t = Transcript::new("kist/v1/pair-ack");
    t.append("welcome", &welcome.digest());
    t
}

// ─── Sponsor ────────────────────────────────────────────────────────────────

/// What the sponsor needs to certify a new device.
#[derive(Debug, Clone)]
pub struct SponsorContext {
    /// Pairing secret from the joiner's ticket.
    pub secret: PairingSecret,
    /// The sponsor's account.
    pub did: String,
    /// The account keys, to certify and to hand over.
    pub account: AccountKeys,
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
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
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
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
pub enum SponsorEvent {
    /// A message arrived from the joiner.
    Received(PairingMessage),
    /// The user approved the pending device.
    Approved,
    /// The user rejected the pending device.
    Rejected,
}

/// Work [`Sponsor`] asks its driver to do.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
pub enum SponsorEffect {
    /// Show the device and its SAS, and ask the user to approve.
    AskApproval(PendingDevice),
    /// Publish the new device's certificate.
    PublishDevice(DeviceRecord),
    /// Send a message to the joiner.
    Send(PairingMessage),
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
        let pending = PendingDevice {
            public: DevicePublic {
                id: DeviceId::of(&sign, &kem),
                sign,
                kem,
            },
            name,
            kind,
            sas: ctx.secret.sas(&hello),
        };
        Ok((
            Self::AwaitingApproval(ctx, pending.clone(), hello),
            vec![SponsorEffect::AskApproval(pending)],
        ))
    }

    fn on_approved(
        ctx: SponsorContext,
        pending: PendingDevice,
        hello: &Transcript,
    ) -> Result<(Self, Vec<SponsorEffect>)> {
        let cert = cert::certify_device(
            &ctx.did,
            ctx.account.root(),
            &pending.public,
            &pending.name,
            pending.kind,
            ctx.now,
        );
        let sealed = match pending.kind {
            DeviceKind::Full => {
                let aad = account_context(hello);
                Some(pending.public.kem.seal(&aad, &aad, &ctx.account.export())?)
            }
            DeviceKind::Machine => None,
        };
        let (enc, ct) = sealed.map(|s| (s.enc, s.ct)).unzip();
        let welcome =
            welcome_transcript(hello, &ctx.did, &ctx.root, &cert, enc.as_ref(), ct.as_ref());
        let msg = PairingMessage::Welcome {
            did: ctx.did.clone(),
            root: ctx.root.clone(),
            cert: cert.clone(),
            account_enc: enc,
            account_ct: ct,
            mac: ctx.secret.mac(&welcome),
        };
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
            (Self::AwaitingApproval(ctx, pending, hello), SponsorEvent::Approved) => {
                Self::on_approved(ctx, pending, &hello)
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
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
pub enum Joiner {
    /// Not yet started.
    Start(JoinerContext),
    /// Hello sent; waiting for the welcome.
    AwaitingWelcome(JoinerContext, Transcript),
    /// Enrolled.
    Enrolled(Box<LocalIdentity>),
    /// Pairing was abandoned.
    Failed(String),
}

/// Inputs to [`Joiner`].
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
pub enum JoinerEvent {
    /// Send the hello.
    Begin,
    /// A message arrived from the sponsor.
    Received(PairingMessage),
}

/// Work [`Joiner`] asks its driver to do.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)] // moved a handful of times per pairing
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
        hello: &Transcript,
        msg: PairingMessage,
    ) -> Result<(Self, Vec<JoinerEffect>)> {
        let PairingMessage::Welcome {
            did,
            root,
            cert,
            account_enc,
            account_ct,
            mac,
        } = msg
        else {
            return Err(Error::Protocol("expected welcome".into()));
        };
        let welcome = welcome_transcript(
            hello,
            &did,
            &root,
            &cert,
            account_enc.as_ref(),
            account_ct.as_ref(),
        );
        ctx.secret.check(&welcome, &mac)?;

        let root_key = VerifyingKey::from_bytes(&root.root_key)?;
        root_key.verify("root record", root.transcript(&did).as_bytes(), &root.sig)?;
        let VerifiedDevice { public, .. } = cert::verify_device(&did, &root_key, &cert)?;
        if public != ctx.keys.public() || cert.kind != ctx.kind {
            return Err(Error::Protocol("certificate is not for this device".into()));
        }

        let account = match (account_enc, account_ct) {
            (Some(enc), Some(ct)) => {
                let aad = account_context(hello);
                let raw = Zeroizing::new(ctx.keys.open(
                    "account keys",
                    &aad,
                    &aad,
                    &Sealed { enc, ct },
                )?);
                let keys = AccountKeys::import(&raw)?;
                if keys.root().verifying_key() != root_key
                    || keys.account().public_key().to_bytes() != root.account_key
                {
                    return Err(Error::Protocol(
                        "account keys do not match the root record".into(),
                    ));
                }
                Some(keys)
            }
            (None, None) if ctx.kind == DeviceKind::Machine => None,
            _ => {
                return Err(Error::Protocol(
                    "full devices must receive the account keys".into(),
                ));
            }
        };

        let identity = Box::new(LocalIdentity {
            did,
            device: ctx.keys.clone(),
            kind: ctx.kind,
            name: ctx.name.clone(),
            account,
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
                let sas = ctx.secret.sas(&hello);
                Ok((
                    Self::AwaitingWelcome(ctx, hello),
                    vec![JoinerEffect::Send(msg), JoinerEffect::ShowSas(sas)],
                ))
            }
            (Self::AwaitingWelcome(ctx, hello), JoinerEvent::Received(msg)) => {
                Self::on_welcome(&ctx, &hello, msg)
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

    fn setup(kind: DeviceKind) -> (Sponsor, Joiner, AccountKeys) {
        let account = AccountKeys::generate();
        let secret = PairingSecret::generate();
        let sponsor = Sponsor::new(SponsorContext {
            secret: secret.clone(),
            did: "did:alice".into(),
            account: account.clone(),
            root: cert::sign_root("did:alice", &account, 1),
            now: 2,
        });
        let joiner = Joiner::new(JoinerContext {
            secret,
            keys: DeviceKeys::generate(),
            name: "phone".into(),
            kind,
        });
        (sponsor, joiner, account)
    }

    fn sent<E>(effects: &[E], pick: impl Fn(&E) -> Option<&PairingMessage>) -> PairingMessage {
        effects
            .iter()
            .find_map(pick)
            .cloned()
            .expect("a message was sent")
    }

    #[test]
    fn full_device_pairs_and_receives_account_keys() {
        let (sponsor, joiner, account) = setup(DeviceKind::Full);
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let hello = sent(&fx, |e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        });
        let joiner_sas = fx
            .iter()
            .find_map(|e| match e {
                JoinerEffect::ShowSas(s) => Some(s.clone()),
                _ => None,
            })
            .unwrap();

        let (sponsor, fx) = sponsor.handle(SponsorEvent::Received(hello)).unwrap();
        let SponsorEffect::AskApproval(pending) = &fx[0] else {
            panic!("expected approval prompt")
        };
        assert_eq!(pending.sas, joiner_sas);

        let (sponsor, fx) = sponsor.handle(SponsorEvent::Approved).unwrap();
        let welcome = sent(&fx, |e| match e {
            SponsorEffect::Send(m) => Some(m),
            _ => None,
        });
        let (joiner, fx) = joiner.handle(JoinerEvent::Received(welcome)).unwrap();
        let Joiner::Enrolled(identity) = &joiner else {
            panic!("joiner not enrolled")
        };
        assert_eq!(
            identity.account().unwrap().root().verifying_key(),
            account.root().verifying_key()
        );
        let ack = sent(&fx, |e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        });
        let (sponsor, fx) = sponsor.handle(SponsorEvent::Received(ack)).unwrap();
        assert!(sponsor.is_terminal());
        assert!(matches!(fx[0], SponsorEffect::WrapVaultKeys(_)));
    }

    #[test]
    fn wrong_secret_is_refused() {
        let (sponsor, joiner, _) = setup(DeviceKind::Full);
        let Joiner::Start(mut ctx) = joiner else {
            unreachable!()
        };
        ctx.secret = PairingSecret::generate();
        let (_, fx) = Joiner::new(ctx).handle(JoinerEvent::Begin).unwrap();
        let hello = sent(&fx, |e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        });
        assert!(matches!(
            sponsor.handle(SponsorEvent::Received(hello)),
            Err(Error::BadSignature(_))
        ));
    }

    #[test]
    fn machines_never_receive_account_keys() {
        let (sponsor, joiner, _) = setup(DeviceKind::Machine);
        let (joiner, fx) = joiner.handle(JoinerEvent::Begin).unwrap();
        let hello = sent(&fx, |e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        });
        let (sponsor, _) = sponsor.handle(SponsorEvent::Received(hello)).unwrap();
        let (_, fx) = sponsor.handle(SponsorEvent::Approved).unwrap();
        let welcome = sent(&fx, |e| match e {
            SponsorEffect::Send(m) => Some(m),
            _ => None,
        });
        let (joiner, _) = joiner.handle(JoinerEvent::Received(welcome)).unwrap();
        let Joiner::Enrolled(identity) = joiner else {
            panic!("not enrolled")
        };
        assert!(identity.account.is_none());
    }
}
