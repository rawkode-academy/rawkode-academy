//! Pairing over the in-memory channel and over real iroh endpoints.

use std::sync::Mutex;

use async_trait::async_trait;
use dern_core::cert;
use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use dern_core::pairing::{
    Certifier, Joiner, JoinerContext, PairingSecret, PendingDevice, Sponsor, SponsorContext,
};
use dern_core::records::{DeviceRecord, RootRecord};
use dern_p2p::{
    JoinerHooks, JoinerListener, MemoryChannel, PairingTicket, RelayChoice, SponsorHooks,
    connect_to_joiner, drive_joiner, drive_sponsor,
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

#[tokio::test]
async fn pairs_over_iroh_on_loopback() {
    let listener = JoinerListener::bind(RelayChoice::LocalOnly).await.unwrap();
    let ticket = PairingTicket::decode(&listener.ticket().encode()).unwrap();
    let (sponsor, joiner, _) = machines(ticket.secret.clone());
    let joiner_side = async {
        let mut channel = listener.accept().await.unwrap();
        let identity = drive_joiner(joiner, &mut channel, &Recorder::default()).await;
        listener.close().await;
        identity
    };
    let sponsor_side = async {
        let (mut channel, endpoint) = connect_to_joiner(&ticket, RelayChoice::LocalOnly)
            .await
            .unwrap();
        let hooks = Recorder {
            approve: true,
            ..Recorder::default()
        };
        let device = drive_sponsor(sponsor, &mut channel, &hooks).await;
        endpoint.close().await;
        device
    };
    let (identity, device) = tokio::join!(joiner_side, sponsor_side);
    assert_eq!(device.unwrap().public, identity.unwrap().device.public());
}
