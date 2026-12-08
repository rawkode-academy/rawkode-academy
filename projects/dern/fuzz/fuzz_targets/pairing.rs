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

    let mut approved = false;
    for chunk in data.split(|b| *b == 0xff) {
        let Some((&op, body)) = chunk.split_first() else {
            continue;
        };
        let fuzzed = serde_json::from_slice::<PairingMessage>(body).ok();
        let (to_sponsor, event) = match op % 5 {
            0 => (true, Some(SponsorEvent::Approved)),
            1 => (true, Some(SponsorEvent::Rejected)),
            2 => (
                true,
                queue.pop().or(fuzzed.clone()).map(SponsorEvent::Received),
            ),
            3 => (true, fuzzed.map(SponsorEvent::Received)),
            _ => (false, None),
        };
        if to_sponsor {
            let Some(event) = event else { continue };
            approved |= matches!(event, SponsorEvent::Approved);
            match sponsor.clone().handle(event) {
                Ok((s, fx)) => {
                    sponsor = s;
                    for e in fx {
                        match e {
                            SponsorEffect::PublishDevice(_) => {
                                assert!(approved, "certified without approval");
                            }
                            SponsorEffect::Send(m) => queue.push(m),
                            _ => {}
                        }
                    }
                }
                Err(_) => {}
            }
        } else if let Some(m) = serde_json::from_slice::<PairingMessage>(body)
            .ok()
            .or(queue.pop())
        {
            if let Ok((j, fx)) = joiner.clone().handle(JoinerEvent::Received(m)) {
                joiner = j;
                for e in fx {
                    if let JoinerEffect::Send(m) = e {
                        queue.push(m);
                    }
                }
            }
        }
    }
});
