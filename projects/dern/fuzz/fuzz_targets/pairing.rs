//! The sponsor and joiner state machines fed arbitrary messages and user
//! decisions, after an honest hello. Nothing panics, and the sponsor never
//! certifies a device the user did not approve.
#![no_main]

use dern_core::cert;
use dern_core::fsm::StateMachine as _;
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, JoinerEffect, JoinerEvent, PairingMessage, PairingSecret,
    Sponsor, SponsorContext, SponsorEffect, SponsorEvent,
};
use dern_core::records::RootRecord;
use libfuzzer_sys::fuzz_target;

// Key generation is slow; reuse keys and vary only the pairing secret.
fn keys() -> &'static (AccountKeys, RootRecord, DeviceKeys) {
    static K: std::sync::OnceLock<(AccountKeys, RootRecord, DeviceKeys)> =
        std::sync::OnceLock::new();
    K.get_or_init(|| {
        let account = AccountKeys::generate();
        let root = cert::sign_root("did:plc:alice", &account, 1);
        (account, root, DeviceKeys::generate())
    })
}

fuzz_target!(|data: &[u8]| {
    let (account, root, device) = keys();
    let secret = PairingSecret::generate();
    let mut sponsor = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: "did:plc:alice".into(),
        certifier: Certifier::Root(account.clone()),
        root: root.clone(),
        now: 2,
    });
    let mut joiner = Joiner::new(JoinerContext {
        secret,
        expected_did: "did:plc:alice".into(),
        keys: device.clone(),
        name: "phone".into(),
        kind: DeviceKind::Full,
    });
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
    for chunk in data.split(|b| *b == 0xff) {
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
                    joiner_approved |= approve;
                    joiner = j;
                    for e in fx {
                        match e {
                            JoinerEffect::Send(m) => queue.push(m),
                            JoinerEffect::StoreIdentity(id, _) => {
                                assert!(joiner_approved, "stored identity without approval");
                                assert_eq!(id.did, "did:plc:alice");
                            }
                            JoinerEffect::AskApproval(_) => {}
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
                                assert_eq!(id.did, "did:plc:alice");
                            }
                            JoinerEffect::AskApproval(_) => {}
                        }
                    }
                }
            }
        }
    }
});
