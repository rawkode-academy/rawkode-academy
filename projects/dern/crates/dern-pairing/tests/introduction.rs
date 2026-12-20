//! Short-code introductions between two accounts over the in-memory network,
//! honest and with a malicious PDS.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dern_core::Result;
use dern_core::introduction::{IntroductionPayload, IntroductionPost, Peers, session_id};
use dern_core::ports::IntroductionMailbox;
use dern_core::ports::memory::{MemoryClient, MemoryNetwork};
use dern_pairing::{IntroductionHooks, IntroductionTiming, drive_introduction};

const ALICE: &str = "did:plc:alice";
const BOB: &str = "did:plc:bob";

/// A person who confirms only when the code on the other screen matches.
struct Person {
    mine: Arc<Mutex<Option<String>>>,
    theirs: Arc<Mutex<Option<String>>>,
}

#[async_trait]
impl IntroductionHooks for Person {
    async fn approve(&self, code: &str) -> bool {
        *self.mine.lock().unwrap() = Some(code.to_owned());
        for _ in 0..500 {
            if let Some(other) = self.theirs.lock().unwrap().clone() {
                return other == code;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        false
    }
}

fn people() -> (Person, Person) {
    let a = Arc::new(Mutex::new(None));
    let b = Arc::new(Mutex::new(None));
    (
        Person {
            mine: a.clone(),
            theirs: b.clone(),
        },
        Person { mine: b, theirs: a },
    )
}

fn peers(me: &str, my_fp: &str, other: &str, other_fp: &str) -> Peers {
    Peers {
        me: me.into(),
        my_fingerprint: my_fp.into(),
        other: other.into(),
        other_fingerprint: other_fp.into(),
    }
}

fn fast() -> IntroductionTiming {
    IntroductionTiming {
        poll: Duration::from_millis(5),
        timeout: Duration::from_secs(10),
    }
}

#[tokio::test]
async fn two_honest_accounts_confirm_each_other() {
    let net = MemoryNetwork::new();
    let alice = net.client(ALICE, "alice.test");
    let bob = net.client(BOB, "bob.test");
    let (pa, pb) = people();
    // The guest starts first and waits for the host's mailbox.
    let (b, a) = tokio::join!(
        drive_introduction(&bob, peers(BOB, "bb", ALICE, "aa"), &pb, fast()),
        drive_introduction(&alice, peers(ALICE, "aa", BOB, "bb"), &pa, fast()),
    );
    let a = a.unwrap();
    let b = b.unwrap();
    assert_eq!((a.did.as_str(), a.fingerprint.as_str()), (BOB, "bb"));
    assert_eq!((b.did.as_str(), b.fingerprint.as_str()), (ALICE, "aa"));
    assert!(!net.has_introduction(ALICE, &session_id(ALICE, BOB).unwrap()));
}

#[tokio::test]
async fn a_substituted_root_ends_the_exchange_with_nothing_pinned() {
    let net = MemoryNetwork::new();
    let alice = net.client(ALICE, "alice.test");
    let bob = net.client(BOB, "bob.test");
    let (pa, pb) = people();
    // The network served Bob a different root for Alice.
    let (a, b) = tokio::join!(
        drive_introduction(&alice, peers(ALICE, "aa", BOB, "bb"), &pa, fast()),
        drive_introduction(&bob, peers(BOB, "bb", ALICE, "mallory"), &pb, fast()),
    );
    assert!(b.is_err(), "Bob must not pin: {b:?}");
    assert!(a.is_err(), "Alice must not pin: {a:?}");
}

/// Bob's view of the network: the PDS swaps the host's reveal for one of
/// its own choosing.
struct ForgingPds(MemoryClient);

#[async_trait]
impl IntroductionMailbox for ForgingPds {
    async fn open_introduction(&self, guest: &str, session: &str) -> Result<()> {
        self.0.open_introduction(guest, session).await
    }
    async fn post_introduction(
        &self,
        host: &str,
        session: &str,
        post: &IntroductionPost,
    ) -> Result<()> {
        self.0.post_introduction(host, session, post).await
    }
    async fn introduction_posts(
        &self,
        host: &str,
        guest: &str,
        session: &str,
    ) -> Result<Vec<IntroductionPost>> {
        let mut posts = self.0.introduction_posts(host, guest, session).await?;
        for p in &mut posts {
            if matches!(p.payload, IntroductionPayload::Reveal { .. }) {
                p.payload = IntroductionPayload::Reveal {
                    nonce: vec![9u8; 32].into(),
                };
            }
        }
        Ok(posts)
    }
    async fn close_introduction(&self, host: &str, session: &str) -> Result<()> {
        self.0.close_introduction(host, session).await
    }
}

#[tokio::test]
async fn a_forged_reveal_is_refused() {
    let net = MemoryNetwork::new();
    let alice = net.client(ALICE, "alice.test");
    let bob = ForgingPds(net.client(BOB, "bob.test"));
    let (pa, pb) = people();
    let (a, b) = tokio::join!(
        drive_introduction(&alice, peers(ALICE, "aa", BOB, "bb"), &pa, fast()),
        drive_introduction(&bob, peers(BOB, "bb", ALICE, "aa"), &pb, fast()),
    );
    assert!(b.is_err(), "Bob must refuse the forged reveal: {b:?}");
    assert!(a.is_err());
    assert!(pb.mine.lock().unwrap().is_none(), "Bob never saw a code");
}

/// A person who says the codes differ.
struct No;

#[async_trait]
impl IntroductionHooks for No {
    async fn approve(&self, _: &str) -> bool {
        false
    }
}

#[tokio::test]
async fn codes_that_differ_pin_nothing() {
    let net = MemoryNetwork::new();
    let alice = net.client(ALICE, "alice.test");
    let bob = net.client(BOB, "bob.test");
    let (pa, _) = people();
    let (a, b) = tokio::join!(
        drive_introduction(&alice, peers(ALICE, "aa", BOB, "bb"), &pa, fast()),
        drive_introduction(&bob, peers(BOB, "bb", ALICE, "aa"), &No, fast()),
    );
    assert!(a.is_err());
    assert!(b.is_err());
}
