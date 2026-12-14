//! Pairing over the in-memory channel and through a mailbox on a PDS.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dern_core::cert;
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, PairingPost, PairingRole, PairingSecret, PendingDevice,
    Sponsor, SponsorContext,
};
use dern_core::ports::PairingMailbox;
use dern_core::ports::memory::{MemoryClient, MemoryNetwork};
use dern_core::records::{DeviceRecord, RootRecord};
use dern_core::{Error, Result};
use dern_pairing::{
    JoinerHooks, MailboxChannel, MemoryChannel, PairingTicket, SponsorHooks, drive_joiner,
    drive_sponsor,
};

struct Recorder {
    sas: Mutex<Option<String>>,
    published: Mutex<Vec<DeviceRecord>>,
    wrapped: Mutex<Vec<DevicePublic>>,
    stored: Mutex<Vec<LocalIdentity>>,
    approve: bool,
    fail_store: bool,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            sas: Mutex::new(None),
            published: Mutex::new(Vec::new()),
            wrapped: Mutex::new(Vec::new()),
            stored: Mutex::new(Vec::new()),
            approve: true,
            fail_store: false,
        }
    }
}

#[async_trait]
impl SponsorHooks for Recorder {
    async fn approve(&self, device: &PendingDevice) -> bool {
        *self.sas.lock().unwrap() = Some(device.sas.clone());
        self.approve
    }

    async fn publish_device(&self, cert: &DeviceRecord) -> Result<()> {
        self.published.lock().unwrap().push(cert.clone());
        Ok(())
    }

    async fn wrap_vault_keys(&self, device: &DevicePublic) -> Result<()> {
        self.wrapped.lock().unwrap().push(device.clone());
        Ok(())
    }
}

#[async_trait]
impl JoinerHooks for Recorder {
    async fn approve(&self, sas: &str) -> bool {
        *self.sas.lock().unwrap() = Some(sas.to_owned());
        self.approve
    }

    async fn store_identity(&self, identity: &LocalIdentity, _root: &RootRecord) -> Result<()> {
        if self.fail_store {
            return Err(Error::port("keyring", "disk full"));
        }
        self.stored.lock().unwrap().push(identity.clone());
        Ok(())
    }
}

fn machines(secret: PairingSecret) -> (Sponsor, Joiner, AccountKeys) {
    let account = AccountKeys::generate();
    let sponsor = Sponsor::new(SponsorContext {
        secret: secret.clone(),
        did: "did:plc:alice".into(),
        certifier: Certifier::Root(account.clone()),
        root: cert::sign_root("did:plc:alice", &account, 1),
        now: 2,
    });
    let joiner = Joiner::new(JoinerContext {
        secret,
        expected_did: "did:plc:alice".into(),
        keys: DeviceKeys::generate(),
        name: "phone".into(),
        kind: DeviceKind::Full,
    });
    (sponsor, joiner, account)
}

#[tokio::test]
async fn pairs_over_memory_channel() {
    let (sponsor, joiner, account) = machines(PairingSecret::generate());
    let (mut a, mut b) = MemoryChannel::pair();
    let s_hooks = Recorder::default();
    let j_hooks = Recorder::default();
    let (device, identity) = tokio::join!(
        drive_sponsor(sponsor, &mut a, &s_hooks),
        drive_joiner(joiner, &mut b, &j_hooks)
    );
    let (device, identity) = (device.unwrap(), identity.unwrap());
    assert_eq!(device.public, identity.device.public());
    assert!(
        identity.account.is_none(),
        "account keys never cross the wire"
    );
    assert_eq!(
        s_hooks.published.lock().unwrap()[0].device_id,
        identity.device.id()
    );
    drop(account);
    assert_eq!(*s_hooks.sas.lock().unwrap(), *j_hooks.sas.lock().unwrap());
    assert_eq!(s_hooks.published.lock().unwrap().len(), 1);
    assert_eq!(s_hooks.wrapped.lock().unwrap().len(), 1);
    assert_eq!(j_hooks.stored.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn rejection_reaches_the_joiner() {
    let (sponsor, joiner, _) = machines(PairingSecret::generate());
    let (mut sponsor_ch, mut joiner_ch) = MemoryChannel::pair();
    let s_hooks = Recorder {
        approve: false,
        ..Recorder::default()
    };
    let j_hooks = Recorder::default();
    let (sponsor_res, joiner_res) = tokio::join!(
        drive_sponsor(sponsor, &mut sponsor_ch, &s_hooks),
        drive_joiner(joiner, &mut joiner_ch, &j_hooks)
    );
    assert!(sponsor_res.is_err());
    assert!(
        matches!(joiner_res, Err(Error::NotAuthorized(ref m)) if m.contains("rejected by user"))
    );
    assert!(s_hooks.published.lock().unwrap().is_empty());
    assert!(j_hooks.stored.lock().unwrap().is_empty());
}

fn fast(c: MailboxChannel<'_>) -> MailboxChannel<'_> {
    c.with_timing(Duration::from_millis(5), Duration::from_secs(5))
}

#[tokio::test]
async fn pairs_through_the_pds_mailbox_and_clears_it() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let phone = net.client("did:plc:alice", "alice.test");
    // Either side may show the ticket; the other scans it.
    let ticket = PairingTicket::decode(&PairingTicket::generate().encode()).unwrap();
    let session = ticket.secret.session_id();
    let (sponsor, joiner, _) = machines(ticket.secret.clone());
    let joiner_side = async {
        let mut channel = fast(
            MailboxChannel::open(&phone, &ticket.secret, PairingRole::Joiner)
                .await
                .unwrap(),
        );
        drive_joiner(joiner, &mut channel, &Recorder::default()).await
    };
    let sponsor_side = async {
        let mut channel = fast(
            MailboxChannel::open(&laptop, &ticket.secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        drive_sponsor(sponsor, &mut channel, &Recorder::default()).await
    };
    let (identity, device) = tokio::join!(joiner_side, sponsor_side);
    assert_eq!(device.unwrap().public, identity.unwrap().device.public());
    assert!(
        !net.has_pairing_session("did:plc:alice", &session),
        "the sponsor clears the mailbox"
    );
}

// Advance mailbox polling and cleanup on the same virtual clock under CI load.
#[tokio::test(start_paused = true)]
async fn sponsor_rejection_reaches_joiner_over_mailbox_before_cleanup() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let phone = net.client("did:plc:alice", "alice.test");
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let (sponsor, joiner, _) = machines(secret.clone());

    let joiner_side = async {
        let mut channel = fast(
            MailboxChannel::open(&phone, &secret, PairingRole::Joiner)
                .await
                .unwrap(),
        );
        drive_joiner(joiner, &mut channel, &Recorder::default()).await
    };
    let sponsor_side = async {
        let mut channel = fast(
            MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        let hooks = Recorder {
            approve: false,
            ..Recorder::default()
        };
        drive_sponsor(sponsor, &mut channel, &hooks).await
    };

    let (joiner_out, sponsor_out) = tokio::join!(joiner_side, sponsor_side);
    assert!(matches!(
        sponsor_out,
        Err(Error::NotAuthorized(ref m)) if m.contains("rejected by user")
    ));
    assert!(
        matches!(joiner_out, Err(Error::NotAuthorized(ref m)) if m.contains("rejected by user")),
        "joiner must read Reject before mailbox deletion, got {joiner_out:?}"
    );
    assert!(!net.has_pairing_session("did:plc:alice", &session));
}

#[tokio::test]
async fn joiner_rejection_reaches_sponsor_over_mailbox_and_cleans_up() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let phone = net.client("did:plc:alice", "alice.test");
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let (sponsor, joiner, _) = machines(secret.clone());

    let joiner_side = async {
        let mut channel = fast(
            MailboxChannel::open(&phone, &secret, PairingRole::Joiner)
                .await
                .unwrap(),
        );
        let hooks = Recorder {
            approve: false,
            ..Recorder::default()
        };
        drive_joiner(joiner, &mut channel, &hooks).await
    };
    let sponsor_side = async {
        let mut channel = fast(
            MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        drive_sponsor(sponsor, &mut channel, &Recorder::default()).await
    };

    let (joiner_out, sponsor_out) = tokio::join!(joiner_side, sponsor_side);
    assert!(matches!(
        joiner_out,
        Err(Error::NotAuthorized(ref m)) if m.contains("rejected by user")
    ));
    assert!(
        matches!(sponsor_out, Err(Error::NotAuthorized(ref m)) if m.contains("rejected by user")),
        "sponsor must read joiner Reject before mailbox deletion, got {sponsor_out:?}"
    );
    assert!(!net.has_pairing_session("did:plc:alice", &session));
}

#[tokio::test]
async fn a_pds_that_tampers_with_messages_ends_the_pairing() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let phone = net.client("did:plc:alice", "alice.test");
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let (sponsor, joiner, _) = machines(secret.clone());

    // The joiner posts its encrypted hello, then the PDS flips a byte in its ciphertext.
    let mut j = fast(
        MailboxChannel::open(&phone, &secret, PairingRole::Joiner)
            .await
            .unwrap(),
    );
    let joiner_hooks = Recorder::default();
    let joiner_side = drive_joiner(joiner, &mut j, &joiner_hooks);
    let tamper = async {
        loop {
            let mut done = false;
            net.tamper_pairing("did:plc:alice", &session, |posts| {
                for p in posts.iter_mut() {
                    if p.from == PairingRole::Joiner && p.seq == 0 && !p.message.ct.0.is_empty() {
                        p.message.ct.0[0] ^= 1;
                        done = true;
                    }
                }
            });
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    let hooks = Recorder::default();
    let sponsor_side = async {
        tamper.await;
        let mut s = fast(
            MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        drive_sponsor(sponsor, &mut s, &hooks).await
    };
    let (sponsor_out, joiner_out) = tokio::join!(sponsor_side, joiner_side);
    assert!(sponsor_out.is_err(), "tampered message fails AEAD open");
    assert!(joiner_out.is_err());
    assert!(hooks.published.lock().unwrap().is_empty());
    assert!(
        hooks.sas.lock().unwrap().is_none(),
        "never asked to approve"
    );
    assert!(!net.has_pairing_session("did:plc:alice", &session));
}

#[tokio::test]
async fn store_identity_failure_prevents_ack_and_cleans_mailbox() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let phone = net.client("did:plc:alice", "alice.test");
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let (sponsor, joiner, _) = machines(secret.clone());

    let joiner_side = async {
        let mut channel = fast(
            MailboxChannel::open(&phone, &secret, PairingRole::Joiner)
                .await
                .unwrap(),
        );
        let hooks = Recorder {
            fail_store: true,
            ..Recorder::default()
        };
        drive_joiner(joiner, &mut channel, &hooks).await
    };
    let sponsor_hooks = Recorder::default();
    let sponsor_side = async {
        let mut channel = fast(
            MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        drive_sponsor(sponsor, &mut channel, &sponsor_hooks).await
    };

    let (joiner_out, sponsor_out) = tokio::join!(joiner_side, sponsor_side);
    assert!(joiner_out.is_err());
    assert!(sponsor_out.is_err());
    assert!(
        sponsor_hooks.wrapped.lock().unwrap().is_empty(),
        "Ack must not be sent if store_identity fails"
    );
    assert!(!net.has_pairing_session("did:plc:alice", &session));
}

struct FlakyMailbox {
    inner: MemoryClient,
    fail_open: AtomicUsize,
    fail_post: AtomicUsize,
    fail_posts: AtomicUsize,
}

fn dec_nonzero(counter: &AtomicUsize) -> bool {
    let mut cur = counter.load(Ordering::Acquire);
    while let Some(next) = cur.checked_sub(1) {
        match counter.compare_exchange_weak(cur, next, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return true,
            Err(observed) => cur = observed,
        }
    }
    false
}

#[async_trait]
impl PairingMailbox for FlakyMailbox {
    async fn open_session(&self, session: &str) -> Result<()> {
        if dec_nonzero(&self.fail_open) {
            return Err(Error::port("pds", "429 Too Many Requests"));
        }
        self.inner.open_session(session).await
    }

    async fn post(&self, session: &str, post: &PairingPost) -> Result<()> {
        if dec_nonzero(&self.fail_post) {
            return Err(Error::port("pds", "503 Service Unavailable"));
        }
        self.inner.post(session, post).await
    }

    async fn posts(&self, session: &str) -> Result<Vec<PairingPost>> {
        if dec_nonzero(&self.fail_posts) {
            return Err(Error::port("pds", "429 rate limited"));
        }
        self.inner.posts(session).await
    }

    async fn close_session(&self, session: &str) -> Result<()> {
        self.inner.close_session(session).await
    }
}

#[tokio::test]
async fn transient_429_and_5xx_errors_recover_via_backoff() {
    let net = MemoryNetwork::new();
    let laptop = FlakyMailbox {
        inner: net.client("did:plc:alice", "alice.test"),
        fail_open: AtomicUsize::new(1),
        fail_post: AtomicUsize::new(2),
        fail_posts: AtomicUsize::new(2),
    };
    let phone = FlakyMailbox {
        inner: net.client("did:plc:alice", "alice.test"),
        fail_open: AtomicUsize::new(1),
        fail_post: AtomicUsize::new(2),
        fail_posts: AtomicUsize::new(2),
    };
    let secret = PairingSecret::generate();
    let (sponsor, joiner, _) = machines(secret.clone());

    let joiner_side = async {
        let mut channel = fast(
            MailboxChannel::open(&phone, &secret, PairingRole::Joiner)
                .await
                .unwrap(),
        );
        drive_joiner(joiner, &mut channel, &Recorder::default()).await
    };
    let sponsor_side = async {
        let mut channel = fast(
            MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        drive_sponsor(sponsor, &mut channel, &Recorder::default()).await
    };

    let (identity, device) = tokio::join!(joiner_side, sponsor_side);
    assert_eq!(device.unwrap().public, identity.unwrap().device.public());
}

#[tokio::test]
async fn dropping_shared_channel_cleans_up_orphan_mailbox() {
    let net = MemoryNetwork::new();
    let phone: Arc<dyn PairingMailbox> = Arc::new(net.client("did:plc:alice", "alice.test"));
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let channel = MailboxChannel::open_shared(Arc::clone(&phone), &secret, PairingRole::Joiner)
        .await
        .unwrap();
    assert!(net.has_pairing_session("did:plc:alice", &session));
    drop(channel);
    // Allow the spawned cleanup task to run.
    for _ in 0..20 {
        if !net.has_pairing_session("did:plc:alice", &session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(!net.has_pairing_session("did:plc:alice", &session));
}

#[tokio::test]
async fn total_timeout_bounds_entire_pairing_session() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let secret = PairingSecret::generate();
    let (sponsor, _, _) = machines(secret.clone());
    let mut channel = MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
        .await
        .unwrap()
        .with_timing(Duration::from_millis(5), Duration::from_millis(50));
    let start = tokio::time::Instant::now();
    let out = drive_sponsor(sponsor, &mut channel, &Recorder::default()).await;
    assert!(out.is_err());
    assert!(start.elapsed() < Duration::from_secs(1));
}

struct AlwaysFailingPosts(MemoryClient, AtomicBool);

#[async_trait]
impl PairingMailbox for AlwaysFailingPosts {
    async fn open_session(&self, session: &str) -> Result<()> {
        self.0.open_session(session).await
    }
    async fn post(&self, session: &str, post: &PairingPost) -> Result<()> {
        self.0.post(session, post).await
    }
    async fn posts(&self, _session: &str) -> Result<Vec<PairingPost>> {
        self.1.store(true, Ordering::Release);
        Err(Error::port("pds", "500 Internal Server Error"))
    }
    async fn close_session(&self, session: &str) -> Result<()> {
        self.0.close_session(session).await
    }
}

#[tokio::test]
async fn persistent_transient_errors_stop_after_bounded_retries() {
    let net = MemoryNetwork::new();
    let laptop = AlwaysFailingPosts(
        net.client("did:plc:alice", "alice.test"),
        AtomicBool::new(false),
    );
    let secret = PairingSecret::generate();
    let (sponsor, _, _) = machines(secret.clone());
    let mut channel = MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
        .await
        .unwrap()
        .with_timing(Duration::from_millis(2), Duration::from_secs(30));
    let start = tokio::time::Instant::now();
    let out = drive_sponsor(sponsor, &mut channel, &Recorder::default()).await;
    assert!(out.is_err());
    assert!(laptop.1.load(Ordering::Acquire));
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "must stop after bounded retries, not wait full 30s timeout"
    );
}

struct SpoofedMailbox {
    posts: Mutex<Vec<PairingPost>>,
    closed: AtomicBool,
}

#[async_trait]
impl PairingMailbox for SpoofedMailbox {
    async fn open_session(&self, _session: &str) -> Result<()> {
        Ok(())
    }
    async fn post(&self, _session: &str, post: &PairingPost) -> Result<()> {
        self.posts.lock().unwrap().push(post.clone());
        Ok(())
    }
    async fn posts(&self, _session: &str) -> Result<Vec<PairingPost>> {
        Ok(self.posts.lock().unwrap().clone())
    }
    async fn close_session(&self, _session: &str) -> Result<()> {
        self.closed.store(true, Ordering::Release);
        Ok(())
    }
}

#[tokio::test]
async fn mailbox_channel_rejects_duplicate_seq_and_forged_own_role() {
    let secret = PairingSecret::generate();
    let msg = secret.seal_message(
        PairingRole::Joiner,
        0,
        &dern_core::pairing::PairingPayload::Reject {
            reason: "dup".into(),
        },
    );

    // Duplicate peer seq = 0 is rejected and abort closes the mailbox.
    let dup_mb = SpoofedMailbox {
        posts: Mutex::new(vec![
            PairingPost {
                from: PairingRole::Joiner,
                seq: 0,
                message: msg.clone(),
            },
            PairingPost {
                from: PairingRole::Joiner,
                seq: 0,
                message: msg,
            },
        ]),
        closed: AtomicBool::new(false),
    };
    let (sponsor, _, _) = machines(secret.clone());
    let mut ch = fast(
        MailboxChannel::open(&dup_mb, &secret, PairingRole::Sponsor)
            .await
            .unwrap(),
    );
    let err = drive_sponsor(sponsor, &mut ch, &Recorder::default())
        .await
        .unwrap_err();
    assert!(err.to_string().contains("duplicate"), "{err}");
    assert!(dup_mb.closed.load(Ordering::Acquire));

    // Forged message claiming Sponsor role at seq >= sent is rejected.
    let forged_msg = secret.seal_message(
        PairingRole::Sponsor,
        0,
        &dern_core::pairing::PairingPayload::Reject {
            reason: "forged".into(),
        },
    );
    let forged_mb = SpoofedMailbox {
        posts: Mutex::new(vec![PairingPost {
            from: PairingRole::Sponsor,
            seq: 0,
            message: forged_msg,
        }]),
        closed: AtomicBool::new(false),
    };
    let (sponsor2, _, _) = machines(secret.clone());
    let mut ch2 = fast(
        MailboxChannel::open(&forged_mb, &secret, PairingRole::Sponsor)
            .await
            .unwrap(),
    );
    let err2 = drive_sponsor(sponsor2, &mut ch2, &Recorder::default())
        .await
        .unwrap_err();
    assert!(err2.to_string().contains("forged"), "{err2}");
    assert!(forged_mb.closed.load(Ordering::Acquire));
}

struct DelayedSponsorMailbox {
    inner: MemoryClient,
    delay_ack_polls: AtomicUsize,
}

#[async_trait]
impl PairingMailbox for DelayedSponsorMailbox {
    async fn open_session(&self, session: &str) -> Result<()> {
        self.inner.open_session(session).await
    }

    async fn post(&self, session: &str, post: &PairingPost) -> Result<()> {
        self.inner.post(session, post).await
    }

    async fn posts(&self, session: &str) -> Result<Vec<PairingPost>> {
        let posts = self.inner.posts(session).await?;
        // Once Joiner has posted Ack (seq=2), hold Sponsor's poll briefly so
        // Joiner's drive_joiner() finishes and drops MailboxChannel first.
        if posts
            .iter()
            .any(|p| p.from == PairingRole::Joiner && p.seq == 2)
            && self.delay_ack_polls.fetch_add(1, Ordering::AcqRel) == 0
        {
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        Ok(posts)
    }

    async fn close_session(&self, session: &str) -> Result<()> {
        self.inner.close_session(session).await
    }
}

#[tokio::test]
async fn shared_joiner_finish_drop_leaves_mailbox_for_sponsor_ack() {
    let net = MemoryNetwork::new();
    let laptop: Arc<dyn PairingMailbox> = Arc::new(DelayedSponsorMailbox {
        inner: net.client("did:plc:alice", "alice.test"),
        delay_ack_polls: AtomicUsize::new(0),
    });
    let phone: Arc<dyn PairingMailbox> = Arc::new(net.client("did:plc:alice", "alice.test"));
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let (sponsor, joiner, _) = machines(secret.clone());

    let joiner_side = async {
        let mut channel =
            MailboxChannel::open_shared(Arc::clone(&phone), &secret, PairingRole::Joiner)
                .await
                .unwrap()
                .with_timing(Duration::from_millis(5), Duration::from_secs(5));
        let res = drive_joiner(joiner, &mut channel, &Recorder::default()).await;
        drop(channel);
        // Yield so any spawned Drop cleanup task would run before Sponsor finishes.
        tokio::task::yield_now().await;
        res
    };
    let sponsor_side = async {
        let mut channel =
            MailboxChannel::open_shared(Arc::clone(&laptop), &secret, PairingRole::Sponsor)
                .await
                .unwrap()
                .with_timing(Duration::from_millis(5), Duration::from_secs(5));
        drive_sponsor(sponsor, &mut channel, &Recorder::default()).await
    };

    let (identity, device) = tokio::join!(joiner_side, sponsor_side);
    assert_eq!(device.unwrap().public, identity.unwrap().device.public());
    assert!(
        !net.has_pairing_session("did:plc:alice", &session),
        "sponsor must close the mailbox after reading Ack"
    );
}
