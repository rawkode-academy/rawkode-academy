//! Telling extensions about events, on a real Rivet engine (`RIVET_ENGINE_BINARY_PATH`), with
//! stand-ins for the source, the repository and the extensions.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use async_trait::async_trait;
use rivetkit::client::{Client, GetOrCreateOptions};
use rivetkit::prelude::*;
use rivetkit::{Handler, TypedClientExt as _, action};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{Flush, Outbox, SubscriberSource};
use crate::actors::{EXTENSION, REPO, apply_schema, key_id};
use crate::event_log::{EVENT_LOG_SCHEMA, append, index};
use crate::{EventSubscriber, Notify, PlanRef, PullEvents, Pulled, Registration, WhoWants};

/// What the stand-ins do, and what happened to them, by id. The tests of this file share it, so
/// each uses ids of its own.
#[derive(Default)]
struct World {
    /// Who registered for `x.wanted` on each repository.
    registered: HashMap<String, Vec<String>>,
    /// How many notices an extension still refuses.
    refusals: HashMap<String, u32>,
    /// How long an extension takes to answer.
    delays: HashMap<String, Duration>,
    /// What each extension answered: the newest event of each notice.
    heard: HashMap<String, Vec<u64>>,
    /// How often each source started.
    starts: HashMap<String, u32>,
    lookups: HashMap<String, u32>,
}

static WORLD: std::sync::LazyLock<Mutex<World>> = std::sync::LazyLock::new(Mutex::default);

fn world() -> MutexGuard<'static, World> {
    WORLD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn heard(id: &str) -> Vec<u64> {
    world().heard.get(id).cloned().unwrap_or_default()
}

/// Where the events name their project.
const PATHS: &[&str] = &["$.project"];

/// Records an event of type `kind`. With `stop`, the actor only notes down whom to tell, and
/// goes to sleep before it tells anyone.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    kind: String,
    project: Option<String>,
    stop: bool,
}

impl Action for Record {
    type Output = ();

    const NAME: &'static str = "record";
}

/// Records many events of type `x.other`, and tells nobody.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Fill {
    events: u32,
}

impl Action for Fill {
    type Output = ();

    const NAME: &'static str = "fill";
}

/// How many recipients wait to be told.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct CountWaiting {}

impl Action for CountWaiting {
    type Output = usize;

    const NAME: &'static str = "countWaiting";
}

#[derive(Debug)]
struct Source {
    outbox: Arc<Outbox>,
}

#[async_trait]
impl Actor for Source {
    type Input = ();
    type Actions = (Record, Fill, CountWaiting, PullEvents, Flush);
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(ctx: &Ctx<Self>) -> Result<Self> {
        apply_schema(ctx.sql(), EVENT_LOG_SCHEMA).await?;
        index(ctx.sql(), PATHS).await?;
        let id = key_id(ctx.key())?;
        *world().starts.entry(id.clone()).or_default() += 1;
        let mut outbox = Outbox::new(format!("repo:{id}"));
        outbox.set_repo(id.clone());
        outbox.set_event_project(PATHS);
        if id.starts_with("stopped")
            && let Some(outbox) = Arc::get_mut(&mut outbox)
        {
            outbox.guard = Duration::from_secs(3);
        }
        Ok(Self { outbox })
    }
}

impl Handler<Record> for Source {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Record) -> Result<()> {
        let source = self.outbox.source.clone();
        crate::sql::run_tx(ctx.sql(), "record", move |tx| async move {
            let data = json!({ "project": action.project });
            append(&tx, &source, &action.kind, data).await?;
            Ok(())
        })
        .await?;
        let mut nobody = SubscriberSource::Known(Vec::new());
        if action.stop {
            self.outbox.look_up(&ctx, &mut nobody).await?;
            ctx.sleep()?;
        } else {
            self.outbox.flush_later(&ctx, nobody);
        }
        Ok(())
    }
}

impl Handler<Fill> for Source {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Fill) -> Result<()> {
        let fill = format!(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {})
             INSERT INTO _tartan_events (id, type, at_ms, data)
             SELECT hex(randomblob(16)), 'x.other', 1, '{{\"project\":\"web\"}}' FROM n",
            action.events
        );
        ctx.sql().query(&fill, None).await?;
        Ok(())
    }
}

impl Handler<CountWaiting> for Source {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: CountWaiting) -> Result<usize> {
        Ok(crate::deliveries::waiting(ctx.sql()).await?.len())
    }
}

impl Handler<PullEvents> for Source {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: PullEvents) -> Result<Pulled> {
        self.outbox.pull(&ctx, action).await
    }
}

impl Handler<Flush> for Source {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, _action: Flush) -> Result<()> {
        let nobody = SubscriberSource::Known(Vec::new());
        self.outbox.flush(&ctx, nobody).await
    }
}

/// The repository, which knows who registered.
#[derive(Debug)]
struct Registrar;

#[async_trait]
impl Actor for Registrar {
    type Input = ();
    type Actions = (WhoWants,);
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(_ctx: &Ctx<Self>) -> Result<Self> {
        Ok(Self)
    }
}

impl Handler<WhoWants> for Registrar {
    async fn handle(
        self: Arc<Self>,
        ctx: Ctx<Self>,
        action: WhoWants,
    ) -> Result<Vec<EventSubscriber>> {
        let repo_id = key_id(ctx.key())?;
        let mut world = world();
        *world.lookups.entry(repo_id.clone()).or_default() += 1;
        if !action.everyone && !action.kinds.iter().any(|kind| kind.kind == "x.wanted") {
            return Ok(Vec::new());
        }
        let registered = world.registered.get(&repo_id).cloned();
        Ok(registered
            .unwrap_or_default()
            .into_iter()
            .map(|installation_id| EventSubscriber {
                installation_id,
                pool: None,
                plan: PlanRef {
                    repo_id: repo_id.clone(),
                    revision: 7,
                },
            })
            .collect())
    }
}

#[derive(Debug)]
struct Listener;

#[async_trait]
impl Actor for Listener {
    type Input = ();
    type Actions = (Notify,);
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(_ctx: &Ctx<Self>) -> Result<Self> {
        Ok(Self)
    }
}

impl Handler<Notify> for Listener {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Notify) -> Result<()> {
        let id = key_id(ctx.key())?;
        assert_eq!(action.plan.revision, 7);
        let delay = {
            let mut world = world();
            if let Some(refusals) = world.refusals.get_mut(&id).filter(|n| **n > 0) {
                *refusals -= 1;
                bail!("not now");
            }
            world.delays.get(&id).copied()
        };
        if let Some(delay) = delay {
            tokio::time::sleep(delay).await;
        }
        world().heard.entry(id).or_default().push(action.through);
        Ok(())
    }
}

/// A source whose id begins with `name`.
struct Test<'a> {
    client: &'a Client,
    id: String,
}

impl<'a> Test<'a> {
    /// `listeners` registered for `x.wanted`; their ids are answered.
    async fn start(client: &'a Client, name: &str, listeners: &[&str]) -> (Self, Vec<String>) {
        let id = format!("{name}-{}", ulid::Ulid::new());
        let ids: Vec<_> = listeners.iter().map(|l| format!("{id}-{l}")).collect();
        world().registered.insert(id.clone(), ids.clone());
        // Finding the repository does not create it.
        client
            .get_or_create_typed::<Registrar>(REPO, [id.as_str()], GetOrCreateOptions::default())
            .expect("a handle")
            .send(WhoWants {
                source: String::new(),
                project: None,
                kinds: Vec::new(),
                everyone: false,
            })
            .await
            .expect("the repository");
        world().lookups.remove(&id);
        (Self { client, id }, ids)
    }

    async fn send<M: Action>(&self, action: M) -> M::Output
    where
        Source: Handler<M>,
    {
        self.client
            .get_or_create_typed::<Source>(
                "source",
                [self.id.as_str()],
                GetOrCreateOptions::default(),
            )
            .expect("a handle")
            .send(action)
            .await
            .expect("answered")
    }

    async fn record(&self, kind: &str) {
        self.send(Record {
            kind: kind.to_owned(),
            project: None,
            stop: false,
        })
        .await;
    }
}

async fn until(what: &str, within: Duration, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < within, "{what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// One test, because the engine stops with the test that started it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn extensions_are_told_about_events() {
    let mut registry = Registry::new();
    registry.register_actor::<Source>("source");
    registry.register_actor::<Registrar>(REPO);
    registry.register_actor::<Listener>(EXTENSION);
    registry.register_actor::<Sleeper>("sleeper");
    let engine = rivetkit::test::setup(registry).await.expect("an engine");
    let client = engine.client();
    tokio::join!(
        only_those_registered_are_told_and_a_refusal_holds_up_nobody(client),
        a_source_that_stopped_before_it_told_anyone_is_woken_to_do_so(client),
        an_idle_source_stays_awake_for_a_slow_answer(client),
        an_installation_fetches_what_it_registered_for_page_by_page(client),
        a_long_log_is_read_in_steps(client),
        a_call_to_an_actor_falling_asleep_reaches_it_once(client),
    );
    engine.shutdown().await;
}

const SOON: Duration = Duration::from_secs(20);

async fn only_those_registered_are_told_and_a_refusal_holds_up_nobody(client: &Client) {
    let (test, ids) = Test::start(client, "refused", &["willing", "refusing"]).await;
    world().refusals.insert(ids[1].clone(), 1);

    test.record("x.other").await;
    test.record("x.wanted").await;
    until("the willing one hears", SOON, || heard(&ids[0]) == [2]).await;
    test.record("x.wanted").await;
    until("it hears again", SOON, || heard(&ids[0]) == [2, 3]).await;
    assert_eq!(heard(&ids[1]), [0; 0], "it refused, and waits its turn");

    // Its one note covers both events.
    until("the refusing one hears", SOON, || heard(&ids[1]) == [3]).await;
    until("nobody waits", SOON, || true).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(test.send(CountWaiting {}).await, 0);
    assert_eq!(heard(&ids[0]), [2, 3], "nothing is told twice");
    let lookups = world().lookups.get(&test.id).copied();
    assert!(lookups <= Some(3), "a retry looks nobody up: {lookups:?}");
}

async fn a_source_that_stopped_before_it_told_anyone_is_woken_to_do_so(client: &Client) {
    let (test, ids) = Test::start(client, "stopped", &["listener"]).await;
    test.send(Record {
        kind: "x.wanted".to_owned(),
        project: None,
        stop: true,
    })
    .await;
    // Nothing calls the source again.
    until("the listener hears", Duration::from_secs(40), || {
        heard(&ids[0]) == [1]
    })
    .await;
    assert_eq!(world().starts.get(&test.id), Some(&2));
}

/// An idle actor sleeps after 30 seconds, and what it runs in the background is cut off 15
/// seconds later.
async fn an_idle_source_stays_awake_for_a_slow_answer(client: &Client) {
    let (test, ids) = Test::start(client, "slow", &["slow"]).await;
    let slow = Duration::from_secs(50);
    world().delays.insert(ids[0].clone(), slow);
    test.record("x.wanted").await;
    until("the slow one answers", slow + SOON, || {
        heard(&ids[0]) == [1]
    })
    .await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(test.send(CountWaiting {}).await, 0);
    assert_eq!(world().starts.get(&test.id), Some(&1), "it did not sleep");
    assert_eq!(heard(&ids[0]), [1], "it is told once");
}

async fn an_installation_fetches_what_it_registered_for_page_by_page(client: &Client) {
    let (test, _) = Test::start(client, "pulled", &[]).await;
    for (kind, project) in [
        ("x.wanted", Some("web")),
        ("x.wanted", Some("api")),
        ("x.other", Some("web")),
        ("x.wanted", None),
    ] {
        test.send(Record {
            kind: kind.to_owned(),
            project: project.map(str::to_owned),
            stop: false,
        })
        .await;
    }
    let pull = |after, through| PullEvents {
        installation_id: "listener".to_owned(),
        project: "web".to_owned(),
        registrations: vec![Registration {
            event: "x.wanted".parse().expect("a pattern"),
            history: true,
            listed_at: 0,
        }],
        after,
        through,
    };
    let seen = |pulled: &Pulled| pulled.events.iter().map(|e| e.seq).collect::<Vec<_>>();

    let end = test.send(pull(0, None)).await;
    assert_eq!((seen(&end), end.scanned), (vec![], 4));
    let first = test.send(pull(0, Some(3))).await;
    assert_eq!((seen(&first), first.scanned), (vec![1], 3));
    let rest = test.send(pull(3, Some(4))).await;
    assert_eq!((seen(&rest), rest.scanned), (vec![4], 4));

    // More than one page.
    for _ in 0..super::BATCH {
        test.record("x.wanted").await;
    }
    let all = u64::from(super::BATCH) + 4;
    let page = test.send(pull(4, Some(all))).await;
    assert_eq!(page.events.len(), super::BATCH as usize);
    let page = test.send(pull(page.scanned, Some(all))).await;
    assert_eq!((page.events.len(), page.scanned), (0, all));
}

async fn a_long_log_is_read_in_steps(client: &Client) {
    let (test, ids) = Test::start(client, "long", &["listener"]).await;
    test.send(Fill { events: 2100 }).await;
    test.record("x.wanted").await;
    until("the listener hears", SOON, || heard(&ids[0]) == [2101]).await;
    let lookups = world().lookups.get(&test.id).copied();
    assert_eq!(lookups, Some(3), "one for each step");

    let pulled = test
        .send(PullEvents {
            installation_id: "listener".to_owned(),
            project: "web".to_owned(),
            registrations: vec![Registration {
                event: "x.wanted".parse().expect("a pattern"),
                history: true,
                listed_at: 0,
            }],
            after: 0,
            through: Some(2101),
        })
        .await;
    assert_eq!((pulled.events.len(), pulled.scanned), (1, 2101));
}

/// Goes to sleep whenever it is called.
#[derive(Debug)]
struct Sleeper;

/// The calls that reached a sleeper, by number.
static REACHED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

#[derive(Debug, Serialize, Deserialize)]
struct Call {
    number: u32,
}

impl Action for Call {
    type Output = ();

    const NAME: &'static str = "call";
}

#[async_trait]
impl Actor for Sleeper {
    type Input = ();
    type Actions = (Call,);
    type Events = ();
    type ConnParams = ();
    type Action = action::Raw;

    async fn create(_ctx: &Ctx<Self>) -> Result<Self> {
        Ok(Self)
    }
}

impl Handler<Call> for Sleeper {
    async fn handle(self: Arc<Self>, ctx: Ctx<Self>, action: Call) -> Result<()> {
        REACHED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(action.number);
        // It takes a moment to fall asleep.
        let moment = Duration::from_millis(u64::from(action.number % 7) * 20);
        ctx.wait_until(tokio::time::sleep(moment));
        // It fails when another call already asked for it.
        let _ = ctx.sleep();
        Ok(())
    }
}

async fn a_call_to_an_actor_falling_asleep_reaches_it_once(client: &Client) {
    const CALLERS: u32 = 48;
    const CALLS: u32 = 20;
    let mut calls = tokio::task::JoinSet::new();
    for caller in 0..CALLERS {
        let client = client.clone();
        calls.spawn(async move {
            let mut errors = Vec::new();
            for number in caller * CALLS..(caller + 1) * CALLS {
                let sleeper = crate::clients::TypedClientExt::get_or_create_typed::<Sleeper>(
                    &client,
                    "sleeper",
                    [(number % 4).to_string()],
                    GetOrCreateOptions::default(),
                )
                .expect("a handle");
                tokio::time::sleep(Duration::from_millis(u64::from(number * 37 % 150))).await;
                if let Err(error) = sleeper.send(Call { number }).await {
                    errors.push((number, format!("{error:#}")));
                }
            }
            errors
        });
    }
    let errors = calls.join_all().await.concat();
    let mut reached = REACHED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    reached.sort_unstable();
    // A call can be cut off halfway, and only its caller knows whether it can be repeated.
    for (number, error) in &errors {
        assert!(error.contains("(actor/stopping)"), "{number}: {error}");
    }
    let failed = |number: &u32| errors.iter().any(|(failed, _)| failed == number);
    let answered: Vec<_> = (0..CALLERS * CALLS).filter(|n| !failed(n)).collect();
    let once: Vec<_> = reached.iter().copied().filter(|n| !failed(n)).collect();
    assert_eq!(once, answered);
    assert!(reached.is_sorted_by(|a, b| a < b), "a call arrived twice");
}
