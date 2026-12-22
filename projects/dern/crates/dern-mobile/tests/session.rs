//! Session enforcement in `dern-mobile` (WP-C2): deadlines on an injected
//! clock, the lock fan-out and its listener, the sealed session policy, and
//! no secret result after a lock.

use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use dern_mobile::test_support;
use dern_mobile::{
    AutofillTarget, DernClient, DeviceStatus, GeneratorParams, LockListener, LockReason,
    OverrideConfirmation, SessionConfiguration, SessionPolicy, SessionProcess, SetupListener,
    SponsorListener, UnlockOrigin,
};
use dern_session::ManualClock;
use dern_store::{DeviceKeyProtector, Keyring};

mod common;

use common::{
    DID, SECOND_DID, SECRET, START, add_second_account, app, enrolled, home_of, key, wrong_key,
};

/// Records every lock reason; optionally calls back into the client.
#[derive(Default)]
struct Recorder {
    reasons: Mutex<Vec<LockReason>>,
    sender: OnceLock<tokio::sync::mpsc::UnboundedSender<LockReason>>,
    client: OnceLock<Weak<DernClient>>,
    callbacks: Mutex<Vec<DeviceStatus>>,
}

impl Recorder {
    fn reasons(&self) -> Vec<LockReason> {
        self.reasons.lock().unwrap().clone()
    }
}

impl LockListener for Recorder {
    fn on_locked(&self, reason: LockReason) {
        self.reasons.lock().unwrap().push(reason);
        if let Some(sender) = self.sender.get() {
            let _ = sender.send(reason);
        }
        if let Some(client) = self.client.get().and_then(Weak::upgrade) {
            // Rust holds none of its own locks here: calling back in must
            // not deadlock.
            let _ = client.session_policy();
            let status = tokio::runtime::Handle::current().block_on(client.status());
            self.callbacks.lock().unwrap().push(status);
        }
    }
}

fn listen(client: &DernClient) -> Arc<Recorder> {
    let recorder = Arc::new(Recorder::default());
    client.register_lock_listener(recorder.clone());
    recorder
}

#[tokio::test]
async fn idle_expiry_locks_on_the_next_call_even_with_the_idle_task_asleep() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    let recorder = listen(&client);
    client.unlock(key()).await.unwrap();
    let state = client.session_state().await;
    assert_eq!(state.status, DeviceStatus::Unlocked);
    assert_eq!(state.next_wake_boot_secs, Some(START + 300));
    assert_eq!(state.idle_remaining_secs, Some(300));
    // Let the idle task see the unlock and go back to sleep on its (real
    // time) timer, which the manual clock never fires.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    clock.advance(299);
    client.account().await.unwrap();
    assert_eq!(recorder.reasons(), Vec::<LockReason>::new());
    clock.advance(1);
    let error = client.account().await.unwrap_err();
    assert_eq!(error.to_string(), "Dern is locked");
    assert_eq!(client.status().await, DeviceStatus::Locked);
    assert_eq!(recorder.reasons(), vec![LockReason::Idle]);
    let state = client.session_state().await;
    assert_eq!(state.next_wake_boot_secs, None);
    assert_eq!(state.idle_remaining_secs, None);
}

#[tokio::test]
async fn the_idle_task_locks_with_no_call_arriving() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    let recorder = listen(&client);
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    recorder.sender.set(sender).unwrap();
    client.unlock(key()).await.unwrap();
    // From here the runtime's timers only move when nothing else can run,
    // and nothing calls the client: only the idle task can lock it.
    tokio::time::pause();
    clock.advance(301);
    let reason = tokio::time::timeout(Duration::from_secs(3600), receiver.recv())
        .await
        .expect("the idle task locked")
        .unwrap();
    assert_eq!(reason, LockReason::Idle);
    assert_eq!(recorder.reasons(), vec![LockReason::Idle]);
    assert_eq!(client.status().await, DeviceStatus::Locked);
}

/// Lets every task that is ready run, many times over.
async fn let_tasks_run() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}

#[tokio::test]
async fn the_idle_task_parks_between_events() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    // Timers only move when nothing can run, so a task that keeps waking
    // itself shows up as turns while the test yields.
    tokio::time::pause();
    let parked = |client: &DernClient| client.idle_task_turns();

    // Locked: calls poll the deadline, and polling must not wake the task.
    let_tasks_run().await;
    let before = parked(&client);
    for _ in 0..20 {
        assert_eq!(client.status().await, DeviceStatus::Locked);
    }
    let_tasks_run().await;
    assert!(
        parked(&client) <= before + 1,
        "the idle task kept waking while locked: {} turns after {before}",
        parked(&client)
    );

    // Unlocked: the unlock wakes it once to read the new deadline, then it
    // sleeps on its timer.
    client.unlock(key()).await.unwrap();
    let_tasks_run().await;
    let before = parked(&client);
    for _ in 0..20 {
        client.account().await.unwrap();
    }
    let_tasks_run().await;
    assert!(
        parked(&client) <= before + 1,
        "the idle task kept waking while unlocked: {} turns after {before}",
        parked(&client)
    );

    // Activity moves the deadline: each report wakes it at most once.
    let before = parked(&client);
    client.record_activity().await;
    let_tasks_run().await;
    assert!(parked(&client) <= before + 2);
}

#[tokio::test]
async fn a_new_client_on_the_same_home_starts_locked() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let first = DernClient::with_session(home_of(&dir), app()).await;
    first.unlock(key()).await.unwrap();
    assert_eq!(first.status().await, DeviceStatus::Unlocked);
    let second = DernClient::with_session(home_of(&dir), app()).await;
    let state = second.session_state().await;
    assert_eq!(state.status, DeviceStatus::Locked);
    assert_eq!(state.next_wake_boot_secs, None);
    assert!(second.account().await.is_err());
}

#[tokio::test]
async fn an_extension_unlock_never_extends_the_app_deadline() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    client.unlock(key()).await.unwrap();
    assert_eq!(
        client.session_state().await.next_wake_boot_secs,
        Some(START + 300)
    );
    clock.advance(100);
    client
        .unlock_from(key(), UnlockOrigin::Extension)
        .await
        .unwrap();
    assert_eq!(
        client.session_state().await.next_wake_boot_secs,
        Some(START + 300),
        "a sheet's unlock moved the main app's deadline"
    );

    // A sheet unlocking while the main app is in the background: its
    // session holds for the fill, activity does not extend it, and the main
    // app does not take it over under the default grace of 0.
    let clock = Arc::new(ManualClock::new());
    let client = DernClient::with_session_clock(home_of(&dir), app(), clock.clone());
    let recorder = listen(&client);
    client.app_backgrounded().await;
    client
        .unlock_from(key(), UnlockOrigin::Extension)
        .await
        .unwrap();
    assert_eq!(
        client.session_state().await.next_wake_boot_secs,
        Some(START + 300)
    );
    clock.advance(100);
    client.record_activity().await;
    assert_eq!(
        client.session_state().await.next_wake_boot_secs,
        Some(START + 300),
        "activity after a sheet's unlock moved its deadline"
    );
    client.app_foregrounded().await;
    assert_eq!(client.status().await, DeviceStatus::Locked);
    assert_eq!(recorder.reasons(), vec![LockReason::Background]);
}

#[tokio::test]
async fn an_extension_process_only_ever_unlocks_as_an_extension() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let clock = Arc::new(ManualClock::new());
    let configuration = SessionConfiguration {
        policy_default: None,
        process: SessionProcess::Extension,
    };
    let client = DernClient::with_session_clock(home_of(&dir), configuration, clock.clone());
    client.unlock(key()).await.unwrap();
    clock.advance(100);
    client.record_activity().await;
    assert_eq!(
        client.session_state().await.next_wake_boot_secs,
        Some(START + 300)
    );
    client.unlock_from(key(), UnlockOrigin::App).await.unwrap();
    client.app_foregrounded().await;
    assert_eq!(client.status().await, DeviceStatus::Locked);
}

#[tokio::test]
async fn backgrounding_locks_at_once_by_default() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session_clock(home_of(&dir), app(), Arc::new(ManualClock::new()));
    let recorder = listen(&client);
    client.unlock(key()).await.unwrap();
    client.app_backgrounded().await;
    assert_eq!(client.status().await, DeviceStatus::Locked);
    assert_eq!(recorder.reasons(), vec![LockReason::Background]);
}

#[tokio::test]
async fn os_lock_and_sleep_lock_under_every_policy() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let loosest = SessionPolicy {
        idle_ttl_secs: u64::MAX,
        background_grace_secs: u64::MAX,
    };
    for policy in [None, Some(loosest)] {
        let configuration = SessionConfiguration {
            policy_default: policy,
            process: SessionProcess::App,
        };
        let client = DernClient::with_session_clock(
            home_of(&dir),
            configuration,
            Arc::new(ManualClock::new()),
        );
        let recorder = listen(&client);
        client.unlock(key()).await.unwrap();
        if policy.is_some() {
            // The keyring holds the loosest policy too.
            client
                .set_session_policy(loosest, Some(key()))
                .await
                .unwrap();
            client.app_backgrounded().await;
            assert_eq!(client.status().await, DeviceStatus::Unlocked);
        }
        client.os_locked().await;
        assert_eq!(client.status().await, DeviceStatus::Locked);
        client.unlock(key()).await.unwrap();
        client.system_sleep().await;
        assert_eq!(client.status().await, DeviceStatus::Locked);
        assert_eq!(
            recorder.reasons(),
            vec![LockReason::OsLocked, LockReason::Sleep]
        );
    }
    // The legacy client locks on them too.
    let legacy = DernClient::new(home_of(&dir));
    legacy.unlock(key()).await.unwrap();
    legacy.os_locked().await;
    assert_eq!(legacy.status().await, DeviceStatus::Locked);
}

/// Blocks in `approve` until the test answers, telling it when it was
/// asked.
struct BlockingApprover {
    asked: Mutex<std::sync::mpsc::Sender<()>>,
    answer: Mutex<std::sync::mpsc::Receiver<bool>>,
}

impl BlockingApprover {
    fn new() -> (
        Arc<Self>,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<bool>,
    ) {
        let (asked, asked_receiver) = std::sync::mpsc::channel();
        let (answer_sender, answer) = std::sync::mpsc::channel();
        let approver = Arc::new(Self {
            asked: Mutex::new(asked),
            answer: Mutex::new(answer),
        });
        (approver, asked_receiver, answer_sender)
    }

    fn wait(&self) -> bool {
        self.asked.lock().unwrap().send(()).unwrap();
        self.answer.lock().unwrap().recv().unwrap_or(false)
    }
}

impl SetupListener for BlockingApprover {
    fn open_sign_in(&self, _url: String) {}
    fn show_ticket(&self, _ticket: String) {}
    fn approve_pairing_code(&self, _code: String) -> bool {
        self.wait()
    }
}

impl SponsorListener for BlockingApprover {
    fn show_ticket(&self, _ticket: String) {}
    fn approve(&self, _name: String, _kind: String, _code: String) -> bool {
        self.wait()
    }
}

async fn wait_until_asked(asked: std::sync::mpsc::Receiver<()>) {
    tokio::task::spawn_blocking(move || asked.recv_timeout(Duration::from_secs(10)))
        .await
        .unwrap()
        .expect("the listener was asked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_approval_is_refused_by_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    for session in [true, false] {
        let client = if session {
            DernClient::with_session(home_of(&dir), app()).await
        } else {
            // The legacy client runs the same fan-out.
            DernClient::new(home_of(&dir))
        };
        client.unlock(key()).await.unwrap();

        let (listener, asked, answer) = BlockingApprover::new();
        let pending = tokio::spawn({
            let client = client.clone();
            let listener = listener.clone();
            async move { test_support::setup_approval(&client, listener, "123456".into()).await }
        });
        wait_until_asked(asked).await;
        client.lock().await;
        let approved = tokio::time::timeout(Duration::from_secs(10), pending)
            .await
            .expect("a lock resolves the set-up approval at once")
            .unwrap();
        assert!(!approved);
        // The user taps approve on the stale prompt: it changes nothing.
        answer.send(true).unwrap();

        client.unlock(key()).await.unwrap();
        let (listener, asked, answer) = BlockingApprover::new();
        let pending = tokio::spawn({
            let client = client.clone();
            let listener = listener.clone();
            async move { test_support::sponsor_approval(&client, listener, "654321".into()).await }
        });
        wait_until_asked(asked).await;
        client.lock_with_reason(LockReason::OsLocked).await;
        let approved = tokio::time::timeout(Duration::from_secs(10), pending)
            .await
            .expect("a lock resolves the sponsor approval at once")
            .unwrap();
        assert!(!approved);
        answer.send(true).unwrap();

        // Without a lock, the answer counts.
        let (listener, asked, answer) = BlockingApprover::new();
        let pending = tokio::spawn({
            let client = client.clone();
            let listener = listener.clone();
            async move { test_support::sponsor_approval(&client, listener, "111111".into()).await }
        });
        wait_until_asked(asked).await;
        answer.send(true).unwrap();
        assert!(pending.await.unwrap());
    }
}

/// Installs a release hook that locks `client` just before each secret
/// result is checked, as if the lock arrived while the call was in flight.
fn lock_in_flight(client: &Arc<DernClient>) {
    let weak = Arc::downgrade(client);
    client.set_release_hook(Some(Arc::new(move || {
        let weak = weak.clone();
        Box::pin(async move {
            if let Some(client) = weak.upgrade() {
                client.lock().await;
            }
        })
    })));
}

#[tokio::test]
async fn secrets_started_before_a_lock_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let vault = enrolled(dir.path()).await;
    for client in [
        DernClient::with_session(home_of(&dir), app()).await,
        DernClient::new(home_of(&dir)),
    ] {
        client.unlock(key()).await.unwrap();
        // Without a lock the secret comes out.
        let detail = client.item(vault.clone(), "Bank".into()).await.unwrap();
        assert!(detail.fields.iter().any(|f| f.value == SECRET));
        let export = client
            .export_plaintext_reauth("json".into(), key(), true, false)
            .await
            .unwrap();
        assert!(export.contents.contains(SECRET));

        lock_in_flight(&client);
        let refused = |result: Result<String, dern_mobile::DernError>| {
            let error = result.expect_err("a secret came out after a lock");
            assert_eq!(error.to_string(), "Dern is locked");
            assert!(!error.to_string().contains(SECRET));
        };
        refused(
            client
                .item(vault.clone(), "Bank".into())
                .await
                .map(|d| format!("{d:?}")),
        );
        assert_eq!(client.status().await, DeviceStatus::Locked);

        client.unlock(key()).await.unwrap();
        refused(
            client
                .item_history(vault.clone(), "Bank".into())
                .await
                .map(|h| format!("{h:?}")),
        );
        client.unlock(key()).await.unwrap();
        refused(
            client
                .item_version_diff(vault.clone(), "Bank".into(), 1, 1)
                .await
                .map(|d| format!("{d:?}")),
        );
        client.unlock(key()).await.unwrap();
        refused(
            client
                .export_plaintext_reauth("csv".into(), key(), true, false)
                .await
                .map(|e| e.contents),
        );
        client.unlock(key()).await.unwrap();
        refused(
            client
                .export_plaintext_reauth("json".into(), key(), true, true)
                .await
                .map(|e| e.contents),
        );
        client.unlock(key()).await.unwrap();
        refused(
            client
                .export_dern_backup(key(), "backup password".into())
                .await
                .map(|b| format!("{} bytes", b.contents.len())),
        );
        client.unlock(key()).await.unwrap();
        refused(client.export_passkeys_cxf(None, key(), true).await);
        client.unlock(key()).await.unwrap();
        refused(
            client
                .download_attachment(vault.clone(), "Bank".into(), "blob".into())
                .await
                .map(|b| format!("{} bytes", b.len())),
        );
        client.unlock(key()).await.unwrap();
        refused(
            client
                .generator_history(None)
                .await
                .map(|h| format!("{h:?}")),
        );

        // Shamir: both directions carry a secret.
        client.set_release_hook(None);
        client.unlock(key()).await.unwrap();
        let split = client.shamir_split(SECRET.into(), 2, 3).await.unwrap();
        let shares: Vec<String> = split.shares.iter().map(|s| s.encoded.clone()).collect();
        lock_in_flight(&client);
        refused(client.shamir_split(SECRET.into(), 2, 3).await.map(|s| {
            format!(
                "{:?}",
                s.shares.iter().map(|s| &s.encoded).collect::<Vec<_>>()
            )
        }));
        client.unlock(key()).await.unwrap();
        refused(client.shamir_combine(shares).await.map(|s| s.secret));
        client.set_release_hook(None);
    }
}

#[tokio::test]
async fn shamir_shares_split_and_combine_only_while_unlocked() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    for client in [
        DernClient::with_session(home_of(&dir), app()).await,
        DernClient::new(home_of(&dir)),
    ] {
        let locked =
            |error: dern_mobile::DernError| assert_eq!(error.to_string(), "Dern is locked");
        locked(client.shamir_split(SECRET.into(), 2, 3).await.unwrap_err());
        locked(client.shamir_combine(vec![]).await.unwrap_err());

        client.unlock(key()).await.unwrap();
        let split = client
            .shamir_split("pässwörd ✓".into(), 3, 5)
            .await
            .unwrap();
        assert_eq!((split.threshold, split.total), (3, 5));
        assert_eq!(split.commitment_hex.len(), 64);
        assert_eq!(
            split.shares.iter().map(|s| s.index).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert!(!format!("{split:?}").contains("dern-share:"));
        let encoded: Vec<String> = split.shares.iter().map(|s| s.encoded.clone()).collect();

        // Any three, with blank lines from a paste ignored; two are refused.
        let recovered = client
            .shamir_combine(vec![
                encoded[4].clone(),
                String::new(),
                encoded[0].clone(),
                format!("  {}\n", encoded[2]),
            ])
            .await
            .unwrap();
        assert_eq!(recovered.secret, "pässwörd ✓");
        assert_eq!((recovered.threshold, recovered.shares_used), (3, 3));
        assert!(!format!("{recovered:?}").contains("pässwörd"));
        assert!(client.shamir_combine(encoded[..2].to_vec()).await.is_err());
        assert!(client.shamir_split(SECRET.into(), 2, 17).await.is_err());
        assert!(client.shamir_split(SECRET.into(), 1, 3).await.is_err());

        // Shares the Flutter app split in Dart.
        let flutter: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../dern-core/tests/fixtures/flutter-shamir.json"
        ))
        .unwrap();
        let first = &flutter[1];
        let shares: Vec<String> = first["shares"].as_array().unwrap()[1..4]
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect();
        let recovered = client.shamir_combine(shares).await.unwrap();
        assert_eq!(recovered.secret, first["secret"].as_str().unwrap());

        client.lock().await;
        locked(client.shamir_combine(encoded).await.unwrap_err());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_listener_fires_once_per_lock_for_every_reason_and_may_call_back() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    let recorder = listen(&client);
    recorder.client.set(Arc::downgrade(&client)).unwrap();
    let every = [
        LockReason::Explicit,
        LockReason::Idle,
        LockReason::Background,
        LockReason::OsLocked,
        LockReason::Sleep,
        LockReason::SleepJump,
        LockReason::Quit,
        LockReason::AccountReset,
        LockReason::Purge,
    ];
    for reason in every {
        client.unlock(key()).await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), client.lock_with_reason(reason))
            .await
            .expect("a listener calling back in does not deadlock");
    }
    assert_eq!(recorder.reasons(), every.to_vec());
    // The listener ran after the lock finished: it saw the client locked.
    assert_eq!(
        *recorder.callbacks.lock().unwrap(),
        vec![DeviceStatus::Locked; every.len()]
    );
    // A lock is a lock even when nothing was unlocked.
    client.lock().await;
    assert_eq!(recorder.reasons().len(), every.len() + 1);
}

/// Each trigger Rust has for a lock calls the listener exactly once, with
/// its own reason, however many calls follow it. `SleepJump`, `Quit` and
/// `AccountReset` have no Rust trigger: the app reports them through
/// `lock_with_reason` (above). `Purge` comes from `purge_pds_and_reset`,
/// which needs a PDS: `a_session_purge_and_reset_tells_the_listener_purge_once`
/// in `src/lib.rs` drives it against a mock one.
#[tokio::test(flavor = "multi_thread")]
async fn each_real_trigger_tells_the_listener_once() {
    async fn after(
        dir: &tempfile::TempDir,
        trigger: impl AsyncFnOnce(&DernClient, &ManualClock),
    ) -> Vec<LockReason> {
        let clock = Arc::new(ManualClock::new());
        let client = DernClient::with_session_clock(home_of(dir), app(), clock.clone());
        let recorder = listen(&client);
        client.unlock(key()).await.unwrap();
        trigger(&client, &clock).await;
        // Whatever comes next sees it locked and locks nothing again.
        assert_eq!(client.status().await, DeviceStatus::Locked);
        assert!(client.account().await.is_err());
        client.record_activity().await;
        client.app_foregrounded().await;
        let _ = client.session_state().await;
        // On this multi-thread runtime the idle task may win the race to a
        // passed deadline. It then runs the fan-out, listener included, on
        // its own task, and the calls above already see the client locked.
        // Wait for that notification, then long enough to catch a second.
        for _ in 0..500 {
            if !recorder.reasons().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        recorder.reasons()
    }

    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;

    assert_eq!(
        after(&dir, async |client, _| client.lock().await).await,
        vec![LockReason::Explicit]
    );
    assert_eq!(
        after(&dir, async |client, _| client.os_locked().await).await,
        vec![LockReason::OsLocked]
    );
    assert_eq!(
        after(&dir, async |client, _| client.system_sleep().await).await,
        vec![LockReason::Sleep]
    );
    assert_eq!(
        after(&dir, async |client, _| client.app_backgrounded().await).await,
        vec![LockReason::Background]
    );
    // The lazy check on the next call.
    assert_eq!(
        after(&dir, async |client, clock| {
            clock.advance(300);
            let _ = client.status().await;
        })
        .await,
        vec![LockReason::Idle]
    );
    // An extension's session the main app may not take over.
    assert_eq!(
        after(&dir, async |client, _| {
            client.lock().await;
            client.app_backgrounded().await;
            client
                .unlock_from(key(), UnlockOrigin::Extension)
                .await
                .unwrap();
            client.app_foregrounded().await;
        })
        .await,
        vec![LockReason::Explicit, LockReason::Background]
    );
    // Tightening the policy below the time already idle.
    assert_eq!(
        after(&dir, async |client, clock| {
            clock.advance(120);
            client
                .set_session_policy(
                    SessionPolicy {
                        idle_ttl_secs: 60,
                        background_grace_secs: 0,
                    },
                    None,
                )
                .await
                .unwrap();
        })
        .await,
        vec![LockReason::Idle]
    );
}

#[tokio::test]
async fn loosening_the_policy_needs_reauthentication_and_the_policy_survives_a_lock() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    let default = client.session_policy();
    assert_eq!(default.idle_ttl_secs, 300);
    assert_eq!(default.background_grace_secs, 0);
    let tighter = SessionPolicy {
        idle_ttl_secs: 60,
        background_grace_secs: 0,
    };
    // Nothing changes while locked.
    assert!(client.set_session_policy(tighter, None).await.is_err());

    client.unlock(key()).await.unwrap();
    assert_eq!(
        client.set_session_policy(tighter, None).await.unwrap(),
        tighter
    );
    let looser = SessionPolicy {
        idle_ttl_secs: 600,
        background_grace_secs: 60,
    };
    assert!(client.set_session_policy(looser, None).await.is_err());
    assert!(
        client
            .set_session_policy(looser, Some(wrong_key()))
            .await
            .is_err()
    );
    assert_eq!(client.session_policy(), tighter);
    // Out-of-range values are clamped.
    let clamped = client
        .set_session_policy(
            SessionPolicy {
                idle_ttl_secs: 5,
                background_grace_secs: 0,
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(clamped.idle_ttl_secs, 30);
    assert_eq!(
        client
            .set_session_policy(looser, Some(key()))
            .await
            .unwrap(),
        looser
    );

    client.lock().await;
    assert_eq!(client.session_policy(), looser);
    client.unlock(key()).await.unwrap();
    assert_eq!(client.session_policy(), looser);
    // A new process reads it from the keyring at its first unlock.
    let restarted = DernClient::with_session(home_of(&dir), app()).await;
    assert_eq!(restarted.session_policy(), default);
    restarted.unlock(key()).await.unwrap();
    assert_eq!(restarted.session_policy(), looser);
    assert!(
        restarted
            .session_state()
            .await
            .next_wake_boot_secs
            .is_some()
    );
}

/// A known residual, not a protection: a binary older than the sealed
/// policy drops it when it re-saves the keyring, and the client falls back
/// to its default, which is looser than a policy tightened below it.
#[tokio::test]
async fn a_keyring_resaved_without_the_policy_falls_back_to_the_default() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    client.unlock(key()).await.unwrap();
    let tighter = SessionPolicy {
        idle_ttl_secs: 60,
        background_grace_secs: 0,
    };
    client.set_session_policy(tighter, None).await.unwrap();
    client.lock().await;
    // What an older binary's re-save leaves behind.
    Keyring::new(
        dir.path().join("keyring.json"),
        DeviceKeyProtector::new([7; 32]),
    )
    .update(|contents| {
        contents.session_policy = None;
        Ok(())
    })
    .unwrap();
    let restarted = DernClient::with_session(home_of(&dir), app()).await;
    restarted.unlock(key()).await.unwrap();
    assert_eq!(restarted.session_policy().idle_ttl_secs, 300);
}

#[tokio::test]
async fn every_lock_resets_the_screenshot_opt_in() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    assert!(client.set_screen_capture_allowed(true).await.is_err());
    client.unlock(key()).await.unwrap();
    assert!(!client.session_state().await.screen_capture_allowed);
    client.set_screen_capture_allowed(true).await.unwrap();
    assert!(client.session_state().await.screen_capture_allowed);
    client.lock().await;
    assert!(!client.session_state().await.screen_capture_allowed);
    client.unlock(key()).await.unwrap();
    assert!(!client.session_state().await.screen_capture_allowed);
}

fn password_params() -> GeneratorParams {
    GeneratorParams::Password {
        length: 20,
        uppercase: true,
        lowercase: true,
        digits: true,
        symbols: false,
        exclude_ambiguous: true,
        custom_charset: None,
    }
}

#[tokio::test]
async fn recording_generator_history_while_locked_fails_on_the_session_path() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    let error = client
        .generate_secret(password_params(), None, true)
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "Dern is locked");
    // Without history it needs nothing unlocked.
    client
        .generate_secret(password_params(), None, false)
        .await
        .unwrap();
    // The legacy client keeps skipping the history silently.
    let legacy = DernClient::new(home_of(&dir));
    legacy
        .generate_secret(password_params(), None, true)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_legacy_client_has_no_idle_task() {
    let dir = tempfile::tempdir().unwrap();
    enrolled(dir.path()).await;
    let client = DernClient::new(home_of(&dir));
    let recorder = listen(&client);
    client.unlock(key()).await.unwrap();
    let state = client.session_state().await;
    assert_eq!(state.status, DeviceStatus::Unlocked);
    assert_eq!(state.next_wake_boot_secs, None);
    assert_eq!(state.idle_remaining_secs, None);
    // Lifecycle reports change nothing: the app decides when to lock.
    client.app_backgrounded().await;
    client.record_activity().await;
    tokio::time::pause();
    tokio::time::sleep(Duration::from_hours(24)).await;
    assert_eq!(client.status().await, DeviceStatus::Unlocked);
    assert_eq!(recorder.reasons(), Vec::<LockReason>::new());
    assert!(
        client
            .set_session_policy(
                SessionPolicy {
                    idle_ttl_secs: 60,
                    background_grace_secs: 0
                },
                None
            )
            .await
            .is_err()
    );
    client.lock().await;
    assert_eq!(recorder.reasons(), vec![LockReason::Explicit]);
}

/// A Chrome page at `domain`, as the autofill service reports it.
fn chrome_page(domain: &str) -> AutofillTarget {
    AutofillTarget {
        web_domain: Some(domain.into()),
        web_scheme: Some("https".into()),
        app_package: Some("com.android.chrome".into()),
        app_cert_sha256s: vec![
            "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83".into(),
        ],
        android_build_type: Some("user".into()),
        service_identifiers: vec![],
    }
}

#[tokio::test]
async fn override_records_stay_with_their_account_and_go_on_every_lock() {
    let dir = tempfile::tempdir().unwrap();
    let vault = enrolled(dir.path()).await;
    add_second_account(dir.path());
    for client in [
        DernClient::with_session(home_of(&dir), app()).await,
        DernClient::new(home_of(&dir)),
    ] {
        client.unlock(key()).await.unwrap();
        let fill = client
            .autofill_fill(
                vault.clone(),
                "Bank".into(),
                chrome_page("example.com"),
                Some(OverrideConfirmation::ManualFill),
            )
            .await
            .unwrap();
        assert_eq!(fill.confirmation, Some(OverrideConfirmation::ManualFill));
        assert_eq!(client.autofill_overrides().await.unwrap().len(), 1);
        // Another account never sees them; its own account does again.
        client.switch_account(SECOND_DID.into()).await.unwrap();
        assert_eq!(client.autofill_overrides().await.unwrap(), []);
        client.switch_account(DID.into()).await.unwrap();
        assert_eq!(client.autofill_overrides().await.unwrap().len(), 1);
        // A lock drops them.
        client.lock().await;
        client.unlock(key()).await.unwrap();
        assert_eq!(client.autofill_overrides().await.unwrap(), []);
        client.lock().await;
    }
}

#[tokio::test]
async fn a_lock_mid_passkey_ceremony_refuses_to_return_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let vault = enrolled(dir.path()).await;
    let client = DernClient::with_session(home_of(&dir), app()).await;
    client.unlock(key()).await.unwrap();

    lock_in_flight(&client);
    let created = client
        .create_passkey(dern_mobile::PasskeyCreateParams {
            vault,
            rp_id: "example.com".into(),
            rp_name: None,
            origin: "https://example.com".into(),
            user_handle_b64: dern_core::encoding::b64(b"alice"),
            user_name: "alice".into(),
            user_display_name: None,
            challenge_b64: dern_core::encoding::b64(b"challenge"),
            pub_key_cred_params: vec![-7],
            exclude_credentials_b64: Vec::new(),
            item_name: Some("passkey".into()),
            attach_to_login: None,
            user_verified: false,
        })
        .await;
    assert_eq!(created.unwrap_err().to_string(), "Dern is locked");
}
