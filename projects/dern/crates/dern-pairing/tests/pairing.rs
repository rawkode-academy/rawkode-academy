//! Pairing over the in-memory channel and through a mailbox on a PDS.

use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use dern_core::cert;
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, PairingMessage, PairingRole, PairingSecret, PendingDevice,
    Sponsor, SponsorContext,
};
use dern_core::ports::memory::MemoryNetwork;
use dern_core::records::{DeviceRecord, RootRecord};
use dern_pairing::{
    JoinerHooks, MailboxChannel, MemoryChannel, PairingTicket, SponsorHooks, drive_joiner,
    drive_sponsor,
};

#[derive(Default)]
struct Recorder {
    sas: Mutex<Option<String>>,
    published: Mutex<Vec<DeviceRecord>>,
    wrapped: Mutex<Vec<DevicePublic>>,
    approve: bool,
}

#[async_trait]
impl SponsorHooks for Recorder {
    async fn approve(&self, device: &PendingDevice) -> bool {
        *self.sas.lock().unwrap() = Some(device.sas.clone());
        self.approve
    }

    async fn publish_device(&self, cert: &DeviceRecord) -> dern_core::Result<()> {
        self.published.lock().unwrap().push(cert.clone());
        Ok(())
    }

    async fn wrap_vault_keys(&self, device: &DevicePublic) -> dern_core::Result<()> {
        self.wrapped.lock().unwrap().push(device.clone());
        Ok(())
    }
}

#[async_trait]
impl JoinerHooks for Recorder {
    fn show_sas(&self, sas: &str) {
        *self.sas.lock().unwrap() = Some(sas.to_owned());
    }

    async fn store_identity(
        &self,
        _identity: &LocalIdentity,
        _root: &RootRecord,
    ) -> dern_core::Result<()> {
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
    let s_hooks = Recorder {
        approve: true,
        ..Recorder::default()
    };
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
}

#[tokio::test]
async fn rejection_reaches_the_joiner() {
    let (sponsor, joiner, _) = machines(PairingSecret::generate());
    let (mut a, mut b) = MemoryChannel::pair();
    let s_hooks = Recorder::default();
    let j_hooks = Recorder::default();
    let (s, j) = tokio::join!(
        drive_sponsor(sponsor, &mut a, &s_hooks),
        drive_joiner(joiner, &mut b, &j_hooks)
    );
    assert!(s.is_err());
    assert!(j.is_err());
    assert!(s_hooks.published.lock().unwrap().is_empty());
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
        let hooks = Recorder {
            approve: true,
            ..Recorder::default()
        };
        drive_sponsor(sponsor, &mut channel, &hooks).await
    };
    let (identity, device) = tokio::join!(joiner_side, sponsor_side);
    assert_eq!(device.unwrap().public, identity.unwrap().device.public());
    assert!(
        !net.has_pairing_session("did:plc:alice", &session),
        "the sponsor clears the mailbox"
    );
}

#[tokio::test]
async fn a_pds_that_swaps_the_new_devices_keys_ends_the_pairing() {
    let net = MemoryNetwork::new();
    let laptop = net.client("did:plc:alice", "alice.test");
    let phone = net.client("did:plc:alice", "alice.test");
    let secret = PairingSecret::generate();
    let session = secret.session_id();
    let (sponsor, joiner, _) = machines(secret.clone());

    // The joiner posts its hello, then the PDS swaps in its own keys.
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
                    if let PairingMessage::Hello {
                        sign_key, kem_key, ..
                    } = &mut p.message
                    {
                        let mallory = DeviceKeys::generate().public();
                        *sign_key = mallory.sign.to_bytes();
                        *kem_key = mallory.kem.to_bytes();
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
    let hooks = Recorder {
        approve: true,
        ..Recorder::default()
    };
    let sponsor_side = async {
        tamper.await;
        let mut s = fast(
            MailboxChannel::open(&laptop, &secret, PairingRole::Sponsor)
                .await
                .unwrap(),
        );
        let out = drive_sponsor(sponsor, &mut s, &hooks).await;
        s.close().await.unwrap();
        out
    };
    let (sponsor_out, joiner_out) = tokio::join!(sponsor_side, joiner_side);
    assert!(sponsor_out.is_err(), "the swapped hello fails its MAC");
    assert!(joiner_out.is_err());
    assert!(hooks.published.lock().unwrap().is_empty());
    assert!(
        hooks.sas.lock().unwrap().is_none(),
        "never asked to approve"
    );
}
