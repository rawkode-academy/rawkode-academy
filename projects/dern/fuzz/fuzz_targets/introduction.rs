//! The short-code introduction host and guest fed arbitrary messages and
//! decisions. Neither may panic, and either may ask to pin only the anchor
//! it was built with, and only straight after the person confirmed.
#![no_main]

use dern_core::fsm::StateMachine;
use dern_core::introduction::{
    Guest, Host, IntroductionEffect, IntroductionEvent, IntroductionPayload, Peers,
};
use libfuzzer_sys::fuzz_target;

fn peers(me: &str, other: &str, other_fp: &str) -> Peers {
    Peers {
        me: me.into(),
        my_fingerprint: "aa".into(),
        other: other.into(),
        other_fingerprint: other_fp.into(),
    }
}

/// Splits the input into events: a tag byte, then for messages a JSON
/// payload up to the next newline.
fn events(data: &[u8]) -> Vec<IntroductionEvent> {
    let mut out = vec![IntroductionEvent::Begin];
    let mut rest = data;
    while let Some((&tag, tail)) = rest.split_first() {
        match tag % 4 {
            0 => out.push(IntroductionEvent::Decided(true)),
            1 => out.push(IntroductionEvent::Decided(false)),
            _ => {
                let end = tail.iter().position(|&b| b == b'\n').unwrap_or(tail.len());
                if let Ok(p) = serde_json::from_slice::<IntroductionPayload>(&tail[..end]) {
                    out.push(IntroductionEvent::Received(p));
                }
                rest = tail.get(end + 1..).unwrap_or(&[]);
                continue;
            }
        }
        rest = tail;
    }
    out
}

fn drive<M>(mut machine: M, events: &[IntroductionEvent], other: &str, other_fp: &str)
where
    M: StateMachine<Event = IntroductionEvent, Effect = IntroductionEffect>,
{
    for event in events {
        let confirmed = matches!(event, IntroductionEvent::Decided(true));
        let Ok((next, effects)) = machine.handle(event.clone()) else {
            return;
        };
        for e in effects {
            if let IntroductionEffect::Pin(anchor) = e {
                assert!(confirmed, "pinned without the person confirming");
                assert_eq!(anchor.did, other);
                assert_eq!(anchor.fingerprint, other_fp);
            }
        }
        machine = next;
    }
}

fuzz_target!(|data: &[u8]| {
    let events = events(data);
    let host = Host::new(peers("did:plc:alice", "did:plc:bob", "bb")).unwrap();
    drive(host, &events, "did:plc:bob", "bb");
    let guest = Guest::new(peers("did:plc:bob", "did:plc:alice", "cc")).unwrap();
    drive(guest, &events, "did:plc:alice", "cc");
});
