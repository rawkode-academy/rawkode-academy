//! Passkeys another password manager handed over, waiting for the user to
//! choose a vault for each.
//!
//! The other app covers Dern while it sends them, so Dern may be locked when
//! they arrive. They are held in this process's memory only, never written
//! anywhere, and nothing about them but their number can be read while Dern
//! is locked. They are wiped [`HELD_WHILE_LOCKED_SECS`] after the lock, when
//! the user discards them, when they are saved, and when the account is reset
//! or purged.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use dern_core::engine::{Engine, PasskeyImportOutcome, PasskeyPlacement};
use dern_core::passkey::{CxfPasskey, CxfPasskeyProblem, read_cxf_passkeys};
use dern_core::ports::{Clock, Network, TrustStore};
use dern_core::vault::VaultRef;
use dern_session::LockReason;
use zeroize::Zeroizing;

use crate::{DernClient, DernError, Result};

/// How long received passkeys outlive a lock, in seconds.
const HELD_WHILE_LOCKED_SECS: u64 = 10 * 60;

/// The longest the wiping task sleeps before it looks at the clock again: its
/// timer pauses while the device sleeps.
const WIPE_TASK_MAX_SLEEP: Duration = Duration::from_secs(30);

/// Stands for a missing boot clock: later than any time it can show.
const NO_CLOCK: u64 = u64::MAX;

/// What Dern can do with a received passkey.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReceivedPasskeyStatus {
    /// Dern doesn't have it yet.
    New,
    /// Dern already has this passkey, and keeps its own copy.
    Stored,
    /// Another passkey in Dern has the same credential id. Dern keeps its own
    /// and never takes this one.
    Conflicting,
    /// Its website is missing or is not one a passkey can belong to.
    BadWebsite,
    /// Its private key is damaged or of a kind Dern can't sign with.
    BadKey,
    /// Something else every passkey needs is missing or damaged.
    Damaged,
}

/// A received passkey as the user sees it. It never holds a key.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReceivedPasskey {
    /// Names it in [`PasskeyChoice`], for as long as this transfer is held.
    pub id: u32,
    /// The vaults or folders the other app kept it in, or empty when it
    /// didn't say.
    pub collections: Vec<String>,
    /// The other app's account, or empty.
    pub account: String,
    /// The other app's title for it, or empty.
    pub title: String,
    /// The website it signs in to, or empty.
    pub rp_id: String,
    /// The user name it signs in as, or empty.
    pub user_name: String,
    /// What Dern can do with it.
    pub status: ReceivedPasskeyStatus,
    /// The name of the vault Dern already has it in.
    pub stored_in: Option<String>,
    /// Whether it carries secrets for extensions such as PRF, which Dern
    /// keeps but doesn't use yet.
    pub has_extensions: bool,
}

/// Where to save a received passkey.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyChoice {
    /// [`ReceivedPasskey::id`].
    pub id: u32,
    /// The vault to save it in.
    pub vault: String,
}

/// What became of a passkey the user chose a vault for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PasskeyChoiceOutcome {
    /// Saved in the vault.
    Saved,
    /// Dern already had it, so nothing was written.
    AlreadyStored,
    /// Another passkey in Dern has its credential id, so nothing was written.
    Conflicting,
    /// The vault's rules don't allow it.
    Refused,
    /// The vault could not be written to. The passkey is still held, so the
    /// user can try again.
    NotSaved,
}

/// The outcome for one [`PasskeyChoice`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PasskeyChoiceResult {
    /// [`PasskeyChoice::id`].
    pub id: u32,
    /// What became of it.
    pub outcome: PasskeyChoiceOutcome,
}

/// The passkeys held, with when Dern last locked over them.
struct Held {
    passkeys: Vec<(u32, CxfPasskey)>,
    /// The boot-clock second the countdown started, `None` while unlocked.
    /// [`NO_CLOCK`] when the device had no clock to say, which counts as
    /// run out.
    locked_at: Option<u64>,
}

/// Where a client holds received passkeys.
#[derive(Default)]
pub(crate) struct TransferSlot(Mutex<Option<Held>>);

impl TransferSlot {
    fn held(&self) -> MutexGuard<'_, Option<Held>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wipes the passkeys if their time is up at `now`, a boot-clock second,
    /// or if there is no clock to tell. Returns whether any are still held.
    fn expire(&self, now: Option<u64>) -> bool {
        let mut held = self.held();
        let expired = held.as_ref().is_some_and(|held| {
            held.locked_at.is_some_and(|since| {
                now.and_then(|now| now.checked_sub(since))
                    .is_none_or(|elapsed| elapsed >= HELD_WHILE_LOCKED_SECS)
            })
        });
        if expired {
            *held = None;
        }
        held.is_some()
    }

    fn count(&self) -> usize {
        self.held().as_ref().map_or(0, |held| held.passkeys.len())
    }

    /// Starts the countdown. Resetting or purging the account wipes at once.
    pub(crate) fn locked(&self, reason: LockReason, now: Option<u64>) {
        let mut held = self.held();
        if matches!(reason, LockReason::AccountReset | LockReason::Purge) {
            *held = None;
        } else if let Some(held) = held.as_mut() {
            held.locked_at.get_or_insert(now.unwrap_or(NO_CLOCK));
        }
    }

    /// Stops the countdown, unless it has run out.
    pub(crate) fn unlocked(&self, now: Option<u64>) {
        self.expire(now);
        if let Some(held) = self.held().as_mut() {
            held.locked_at = None;
        }
    }

    fn snapshot(&self) -> Vec<(u32, CxfPasskey)> {
        self.held()
            .as_ref()
            .map_or_default(|held| held.passkeys.clone())
    }

    fn forget(&self, ids: &[u32]) {
        let mut held = self.held();
        if let Some(inner) = held.as_mut() {
            inner.passkeys.retain(|(id, _)| !ids.contains(id));
            if inner.passkeys.is_empty() {
                *held = None;
            }
        }
    }
}

/// Wipes the passkeys in `slot` when their time is up. Ends when there are
/// none, or when the client is gone.
async fn wipe_task(slot: Weak<TransferSlot>, clock: Arc<dyn dern_session::Clock>) {
    loop {
        tokio::time::sleep(WIPE_TASK_MAX_SLEEP).await;
        match slot.upgrade() {
            Some(slot) if slot.expire(clock.now().boot) => {}
            _ => return,
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Takes the passkeys of `document`, the FIDO CXF JSON another password
    /// manager sent, and holds them until the user has chosen vaults for them.
    /// Works while Dern is locked. Returns how many there are; the ones Dern
    /// can't keep count too, and [`Self::received_passkeys`] says why. A
    /// document without a passkey changes nothing.
    ///
    /// Passkeys still held from an earlier transfer are replaced.
    pub async fn receive_passkeys(&self, document: Vec<u8>) -> Result<u32> {
        let document = Zeroizing::new(document);
        let text = std::str::from_utf8(&document)
            .map_err(|_| DernError::new("the transfer is not text"))?;
        let passkeys: Vec<_> = (0..).zip(read_cxf_passkeys(text)?).collect();
        let count = u32::try_from(passkeys.len())
            .map_err(|_| DernError::new("the transfer has too many passkeys"))?;
        if count == 0 {
            return Ok(0);
        }
        // Held under the mutex every lock and unlock takes, so the countdown
        // always agrees with the session.
        let unlocked = self.unlocked_guard().await;
        let clock = self.transfer_clock();
        let locked_at = unlocked
            .is_none()
            .then(|| clock.now().boot.unwrap_or(NO_CLOCK));
        *self.passkey_transfer.held() = Some(Held {
            passkeys,
            locked_at,
        });
        drop(unlocked);
        tokio::spawn(wipe_task(Arc::downgrade(&self.passkey_transfer), clock));
        Ok(count)
    }

    /// How many received passkeys are waiting for a vault. Says nothing else
    /// about them, so it also answers while Dern is locked.
    pub fn received_passkey_count(&self) -> u32 {
        if self
            .passkey_transfer
            .expire(self.transfer_clock().now().boot)
        {
            u32::try_from(self.passkey_transfer.count()).unwrap_or(u32::MAX)
        } else {
            0
        }
    }

    /// The received passkeys, and which of them Dern already has. Needs Dern
    /// to be unlocked.
    pub async fn received_passkeys(&self) -> Result<Vec<ReceivedPasskey>> {
        let started = self.lock_generation.start();
        let res = async {
            let engine = self.engine().await?;
            describe(engine.as_ref(), &self.passkey_transfer.snapshot()).await
        }
        .await;
        self.release(started, res).await
    }

    /// Saves each chosen passkey in its vault, as a new item, and says what
    /// became of each, in order. Saved ones and ones Dern already had are no
    /// longer held; every other one still is, so this can run again.
    pub async fn import_received_passkeys(
        &self,
        choices: Vec<PasskeyChoice>,
    ) -> Result<Vec<PasskeyChoiceResult>> {
        let engine = self.engine().await?;
        let results =
            import_choices(engine.as_ref(), &self.passkey_transfer.snapshot(), &choices).await?;
        let done: Vec<u32> = results
            .iter()
            .filter(|r| {
                matches!(
                    r.outcome,
                    PasskeyChoiceOutcome::Saved | PasskeyChoiceOutcome::AlreadyStored
                )
            })
            .map(|r| r.id)
            .collect();
        self.passkey_transfer.forget(&done);
        Ok(results)
    }

    /// Wipes the received passkeys. The other app still has them.
    pub fn discard_received_passkeys(&self) {
        *self.passkey_transfer.held() = None;
    }
}

impl DernClient {
    /// The clock the countdown runs on: the session's, or the device's.
    pub(crate) fn transfer_clock(&self) -> Arc<dyn dern_session::Clock> {
        self.session.as_ref().map_or_else(
            || Arc::new(dern_session::SystemClock) as Arc<dyn dern_session::Clock>,
            |session| session.clock(),
        )
    }
}

async fn describe<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    passkeys: &[(u32, CxfPasskey)],
) -> Result<Vec<ReceivedPasskey>> {
    let readable: Vec<_> = passkeys
        .iter()
        .filter_map(|(_, p)| p.credential.as_ref().ok())
        .collect();
    let mut stored = engine
        .find_stored_passkeys(&readable, true)
        .await?
        .into_iter();
    Ok(passkeys
        .iter()
        .map(|(id, passkey)| {
            let (status, stored_in) = match &passkey.credential {
                Ok(_) => match stored.next().flatten() {
                    None => (ReceivedPasskeyStatus::New, None),
                    Some(found) if found.same => {
                        (ReceivedPasskeyStatus::Stored, Some(found.vault_name))
                    }
                    Some(found) => (ReceivedPasskeyStatus::Conflicting, Some(found.vault_name)),
                },
                Err(CxfPasskeyProblem::RelyingParty | CxfPasskeyProblem::Missing("rpId")) => {
                    (ReceivedPasskeyStatus::BadWebsite, None)
                }
                Err(
                    CxfPasskeyProblem::PrivateKey
                    | CxfPasskeyProblem::PublicKeyMismatch
                    | CxfPasskeyProblem::Missing("key")
                    | CxfPasskeyProblem::Unreadable("key"),
                ) => (ReceivedPasskeyStatus::BadKey, None),
                Err(_) => (ReceivedPasskeyStatus::Damaged, None),
            };
            let credential = passkey.credential.as_ref().ok();
            ReceivedPasskey {
                id: *id,
                collections: passkey.collections.clone(),
                account: passkey.account.clone(),
                title: passkey.title.clone(),
                rp_id: passkey.rp_id.clone(),
                user_name: credential.map_or_default(|c| c.user_name.clone()),
                status,
                stored_in,
                has_extensions: credential.is_some_and(|c| c.extensions.is_some()),
            }
        })
        .collect())
}

async fn import_choices<N: Network, T: TrustStore, C: Clock>(
    engine: &Engine<N, T, C>,
    passkeys: &[(u32, CxfPasskey)],
    choices: &[PasskeyChoice],
) -> Result<Vec<PasskeyChoiceResult>> {
    let mut placements = Vec::with_capacity(choices.len());
    for choice in choices {
        let credential = passkeys
            .iter()
            .find(|(id, _)| *id == choice.id)
            .and_then(|(_, p)| p.credential.as_ref().ok())
            .ok_or_else(|| DernError::new("this passkey is no longer waiting to be saved"))?;
        placements.push(PasskeyPlacement {
            vault: VaultRef::parse(&choice.vault)?,
            credential: credential.clone(),
        });
    }
    let outcomes = engine.import_passkeys(&placements).await?;
    Ok(choices
        .iter()
        .zip(outcomes)
        .map(|(choice, outcome)| PasskeyChoiceResult {
            id: choice.id,
            outcome: match outcome {
                PasskeyImportOutcome::Saved { .. } => PasskeyChoiceOutcome::Saved,
                PasskeyImportOutcome::Stored(found) if found.same => {
                    PasskeyChoiceOutcome::AlreadyStored
                }
                PasskeyImportOutcome::Stored(_) => PasskeyChoiceOutcome::Conflicting,
                PasskeyImportOutcome::Refused(_) => PasskeyChoiceOutcome::Refused,
                PasskeyImportOutcome::NotSaved(_) => PasskeyChoiceOutcome::NotSaved,
            },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use dern_core::encoding::{Bytes, b64};
    use dern_core::passkey::{PasskeyCreateRequest, create_credential};
    use dern_core::ports::memory::MemoryNetwork;
    use dern_core::ports::memory::MemoryTrust;
    use dern_core::ports::{SpacePolicy, SystemClock};

    use super::*;

    fn passkey_json(rp_id: &str) -> serde_json::Value {
        let request = PasskeyCreateRequest::new(
            rp_id,
            format!("https://{rp_id}"),
            Bytes(vec![1, 2, 3]),
            "alice",
            Bytes(b"webauthn-create-challenge-32bytes!".to_vec()),
        );
        let made = create_credential(&request, 1).unwrap();
        serde_json::json!({
            "type": "passkey",
            "credentialId": made.credential.credential_id_b64(),
            "rpId": rp_id,
            "username": "alice",
            "userHandle": "AQID",
            "key": b64(made.credential.private_key.as_slice()),
            "fido2Extensions": {"hmacCredentials": {"credWithUV": "c2VjcmV0"}},
        })
    }

    #[tokio::test]
    async fn every_received_passkey_goes_to_the_vault_chosen_for_it() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "phone",
        )
        .await
        .unwrap();
        let home = engine
            .create_vault("Home", SpacePolicy::Members, None)
            .await
            .unwrap();
        let work = engine
            .create_vault("Work", SpacePolicy::Members, None)
            .await
            .unwrap();
        let mut bad_key = passkey_json("bad.example.com");
        bad_key["key"] = "AAAA".into();
        let mut bad_site = passkey_json("bad.example.com");
        bad_site["rpId"] = "co.uk".into();
        let mut damaged = passkey_json("bad.example.com");
        damaged["credentialId"] = "".into();
        let credentials = [
            passkey_json("one.example.com"),
            bad_key,
            passkey_json("two.example.com"),
            bad_site,
            damaged,
        ];
        let items: Vec<_> = credentials
            .iter()
            .enumerate()
            .map(|(n, c)| serde_json::json!({"id": n.to_string(), "credentials": [c]}))
            .collect();
        let document = serde_json::json!({
            "version": {"major": 1, "minor": 0},
            "accounts": [{
                "id": "a",
                "username": "alice@example.com",
                "collections": [{"id": "c", "title": "Office", "items": [{"item": "2"}]}],
                "items": items,
            }],
        });
        let held: Vec<_> = (0..)
            .zip(read_cxf_passkeys(&document.to_string()).unwrap())
            .collect();

        let seen = describe(&engine, &held).await.unwrap();
        assert_eq!(
            seen.iter().map(|p| p.status).collect::<Vec<_>>(),
            [
                ReceivedPasskeyStatus::New,
                ReceivedPasskeyStatus::BadKey,
                ReceivedPasskeyStatus::New,
                ReceivedPasskeyStatus::BadWebsite,
                ReceivedPasskeyStatus::Damaged,
            ]
        );
        assert_eq!(seen[2].collections, ["Office"]);
        assert!(seen[0].has_extensions);
        assert!(!format!("{seen:?}").contains("c2VjcmV0"));

        let choose = |id, vault: &VaultRef| PasskeyChoice {
            id,
            vault: vault.to_string(),
        };
        let results = import_choices(&engine, &held, &[choose(0, &home), choose(2, &work)])
            .await
            .unwrap();
        assert!(
            results
                .iter()
                .all(|r| r.outcome == PasskeyChoiceOutcome::Saved)
        );
        for (vault, site) in [(&home, "one.example.com"), (&work, "two.example.com")] {
            let there = engine.list_passkeys(Some(vault), false).await.unwrap();
            assert_eq!(there.len(), 1);
            assert_eq!(there[0].credential.rp_id, site);
        }
        let seen = describe(&engine, &held).await.unwrap();
        assert_eq!(seen[2].status, ReceivedPasskeyStatus::Stored);
        assert_eq!(seen[2].stored_in.as_deref(), Some("Work"));
        // One that can't be kept can't be chosen, and nor can an unknown one.
        assert!(
            import_choices(&engine, &held, &[choose(1, &home)])
                .await
                .is_err()
        );
        assert!(
            import_choices(&engine, &held, &[choose(9, &home)])
                .await
                .is_err()
        );
    }

    /// A large transfer, a tenth of it unreadable, that a lock stopped after
    /// the first vault: the app never heard what was saved. Running it again
    /// saves the rest, nothing twice, and never touches what Dern had.
    #[tokio::test]
    async fn a_large_transfer_stopped_halfway_completes_without_loss_or_copies() {
        const COUNT: u32 = 130;
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "phone",
        )
        .await
        .unwrap();
        let home = engine
            .create_vault("Home", SpacePolicy::Members, None)
            .await
            .unwrap();
        let work = engine
            .create_vault("Work", SpacePolicy::Members, None)
            .await
            .unwrap();

        // Dern had passkey 1, and one whose credential id passkey 2 borrows.
        let had = passkey_json("site1.example.com");
        let mut borrowed = passkey_json("bank.example.com");
        let clashing = passkey_json("site2.example.com");
        borrowed["credentialId"] = clashing["credentialId"].clone();
        let transfer = |credentials: &[serde_json::Value]| {
            let items: Vec<_> = credentials
                .iter()
                .enumerate()
                .map(|(n, c)| serde_json::json!({"id": n.to_string(), "credentials": [c]}))
                .collect();
            let document = serde_json::json!({
                "version": {"major": 1, "minor": 0},
                "accounts": [{"id": "a", "username": "alice", "items": items}],
            });
            (0..)
                .zip(read_cxf_passkeys(&document.to_string()).unwrap())
                .collect::<Vec<(u32, _)>>()
        };
        let choose = |id, vault: &VaultRef| PasskeyChoice {
            id,
            vault: vault.to_string(),
        };
        let already = transfer(&[had.clone(), borrowed]);
        import_choices(&engine, &already, &[choose(0, &home), choose(1, &home)])
            .await
            .unwrap();
        let before = engine.list_passkeys(Some(&home), false).await.unwrap();
        assert_eq!(before.len(), 2);

        let mut credentials: Vec<_> = (0..COUNT)
            .map(|n| passkey_json(&format!("site{n}.example.com")))
            .collect();
        credentials[1] = had;
        credentials[2] = clashing;
        for broken in credentials.iter_mut().step_by(10) {
            broken["key"] = "AAAA".into();
        }
        let held = transfer(&credentials);
        let seen = describe(&engine, &held).await.unwrap();
        let with = |status| seen.iter().filter(|p| p.status == status).count();
        assert_eq!(seen.len(), 130);
        assert_eq!(with(ReceivedPasskeyStatus::BadKey), 13);
        assert_eq!(with(ReceivedPasskeyStatus::Stored), 1);
        assert_eq!(with(ReceivedPasskeyStatus::Conflicting), 1);
        assert_eq!(with(ReceivedPasskeyStatus::New), 115);

        // Every one Dern can read is chosen, the clashing one too.
        let choices: Vec<_> = seen
            .iter()
            .filter(|p| p.status != ReceivedPasskeyStatus::BadKey)
            .map(|p| choose(p.id, if p.id < 40 { &home } else { &work }))
            .collect();
        let (first, _) = choices.split_at(36);
        import_choices(&engine, &held, first).await.unwrap();
        let results = import_choices(&engine, &held, &choices).await.unwrap();

        let ended = |outcome| results.iter().filter(|r| r.outcome == outcome).count();
        assert_eq!(ended(PasskeyChoiceOutcome::Conflicting), 1);
        assert_eq!(ended(PasskeyChoiceOutcome::AlreadyStored), 35);
        assert_eq!(ended(PasskeyChoiceOutcome::Saved), 81);
        let in_home = engine.list_passkeys(Some(&home), false).await.unwrap();
        let in_work = engine.list_passkeys(Some(&work), false).await.unwrap();
        // Two it had and 34 new ones, then the other 81.
        assert_eq!((in_home.len(), in_work.len()), (36, 81));
        for kept in &before {
            let now = in_home.iter().find(|p| p.item_id == kept.item_id).unwrap();
            assert!(now.credential == kept.credential, "{}", kept.item_id);
        }
        let ids: std::collections::BTreeSet<_> = in_home
            .iter()
            .chain(&in_work)
            .map(|p| p.credential.credential_id_b64())
            .collect();
        assert_eq!(ids.len(), 117);
    }
}
