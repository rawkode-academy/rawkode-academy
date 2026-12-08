//! The sponsor and joiner state machines fed arbitrary messages and user
//! decisions across both `Certifier::Root` and `Certifier::Device`, plus
//! `expected_did` mismatches and `PairingTicket::decode_at`.
#![no_main]

use std::sync::OnceLock;

use dern_core::cert;
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, JoinerEffect, JoinerEvent, PairingMessage, PairingSecret,
    Sponsor, SponsorContext, SponsorEffect, SponsorEvent,
};
use dern_core::records::{DeviceRecord, RootRecord};
use dern_pairing::PairingTicket;
use libfuzzer_sys::fuzz_target;

// Key generation is slow; reuse keys and vary only the pairing secret.
fn keys() -> &'static (
    AccountKeys,
    RootRecord,
    DeviceKeys,
    DeviceRecord,
    DeviceKeys,
) {
    static K: OnceLock<(
        AccountKeys,
        RootRecord,
        DeviceKeys,
        DeviceRecord,
        DeviceKeys,
    )> = OnceLock::new();
    K.get_or_init(|| {
        let account = AccountKeys::generate();
        let root = cert::sign_root("did:plc:alice", &account, 1);
        let sponsor_dev = DeviceKeys::generate();
        let sponsor_cert = cert::certify_device(
            "did:plc:alice",
            account.root(),
            &sponsor_dev.public(),
            "laptop",
            DeviceKind::Full,
            1,
        )
        .unwrap();
        (
            account,
            root,
            sponsor_dev,
            sponsor_cert,
            DeviceKeys::generate(),
        )
    })
}

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data)
        && let Ok(ticket) = PairingTicket::decode_at(s, 1_000)
    {
        if let Some(exp) = ticket.expires_at {
            assert!(exp >= 1_000);
        }
        if let Some(did) = &ticket.did_hint {
            assert!(did.starts_with("did:"));
        }
    }

    let Some((&flags, rest)) = data.split_first() else {
        return;
    };
    let (account, root, sponsor_dev, sponsor_cert, device) = keys();
    let secret = PairingSecret::generate();

    let certifier = if flags & 1 == 0 {
        Certifier::Root(account.clone())
    } else {
        Certifier::Device {
            keys: sponsor_dev.clone(),
            chain: vec![sponsor_cert.clone()],
        }
    };
    let expected_did = if flags & 2 == 0 {
        "did:plc:alice"
    } else {
        "did:plc:bob"
    };

    let mut sponsor = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: "did:plc:alice".into(),
        certifier,
        root: root.clone(),
        now: 2,
    });
    let mut joiner = Joiner::new(JoinerContext {
        secret: secret.clone(),
        expected_did: expected_did.into(),
        keys: device.clone(),
        name: "phone".into(),
        kind: DeviceKind::Full,
    });

    // Also round-trip a PairingTicket bound to this secret & expected_did.
    let ticket = PairingTicket {
        secret,
        expires_at: Some(2_000),
        did_hint: Some(expected_did.into()),
    };
    let decoded_ticket = PairingTicket::decode_at(&ticket.encode(), 1_000).unwrap();
    assert_eq!(decoded_ticket.did_hint.as_deref(), Some(expected_did));

    let Ok((j, fx)) = joiner.handle(JoinerEvent::Begin) else {
        return;
    };
    joiner = j;
    let mut queue: Vec<PairingMessage> = fx
        .into_iter()
        .filter_map(|e| match e {
            JoinerEffect::Send(m) => Some(m),
            _ => None,
        })
        .collect();

    let mut sponsor_approved = false;
    let mut joiner_approved = false;
    let mut joiner_saw_approval_prompt = false;
    for chunk in rest.split(|b| *b == 0xff) {
        let Some((&op, body)) = chunk.split_first() else {
            continue;
        };
        let fuzzed = serde_json::from_slice::<PairingMessage>(body).ok();
        match op % 6 {
            0 => {
                if let Ok((s, fx)) = sponsor.clone().handle(SponsorEvent::Approved) {
                    sponsor_approved = true;
                    sponsor = s;
                    for e in fx {
                        match e {
                            SponsorEffect::PublishDevice(_) => {
                                assert!(sponsor_approved, "certified without approval");
                            }
                            SponsorEffect::Send(m) => queue.push(m),
                            _ => {}
                        }
                    }
                }
            }
            1 => {
                if let Ok((s, fx)) = sponsor.clone().handle(SponsorEvent::Rejected) {
                    sponsor = s;
                    for e in fx {
                        match e {
                            SponsorEffect::PublishDevice(_) => {
                                panic!("certified on reject");
                            }
                            SponsorEffect::Send(m) => queue.push(m),
                            _ => {}
                        }
                    }
                }
            }
            2 | 3 => {
                let msg = if op % 6 == 2 {
                    queue.pop().or(fuzzed)
                } else {
                    fuzzed
                };
                if let Some(m) = msg
                    && let Ok((s, fx)) = sponsor.clone().handle(SponsorEvent::Received(m))
                {
                    sponsor = s;
                    for e in fx {
                        match e {
                            SponsorEffect::PublishDevice(_) => {
                                assert!(sponsor_approved, "certified without approval");
                            }
                            SponsorEffect::Send(m) => queue.push(m),
                            _ => {}
                        }
                    }
                }
            }
            4 => {
                let approve = body.first().is_some_and(|b| b & 1 == 0);
                let ev = if approve {
                    JoinerEvent::Approved
                } else {
                    JoinerEvent::Rejected
                };
                if let Ok((j, fx)) = joiner.clone().handle(ev) {
                    if approve {
                        assert!(joiner_saw_approval_prompt, "approved before AskApproval");
                    }
                    joiner_approved |= approve;
                    joiner = j;
                    for e in fx {
                        match e {
                            JoinerEffect::Send(m) => queue.push(m),
                            JoinerEffect::StoreIdentity(id, _) => {
                                assert!(joiner_approved, "stored identity without approval");
                                assert_eq!(id.did, expected_did);
                            }
                            JoinerEffect::AskApproval(_) => {
                                joiner_saw_approval_prompt = true;
                            }
                        }
                    }
                }
            }
            _ => {
                if let Some(m) = fuzzed.or_else(|| queue.pop())
                    && let Ok((j, fx)) = joiner.clone().handle(JoinerEvent::Received(m))
                {
                    joiner = j;
                    for e in fx {
                        match e {
                            JoinerEffect::Send(m) => queue.push(m),
                            JoinerEffect::StoreIdentity(id, _) => {
                                assert!(joiner_approved, "stored identity without approval");
                                assert_eq!(id.did, expected_did);
                            }
                            JoinerEffect::AskApproval(_) => {
                                joiner_saw_approval_prompt = true;
                            }
                        }
                    }
                }
            }
        }
    }
});
