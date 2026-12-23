//! A repository with many projects: a push applies the settings of all of them at once, in the
//! same number of steps however many there are, and calls no extension. Each extension takes them
//! in when it is next used. An event reaches each extension that registered for it once, also
//! when the extension's actor stops halfway.
//!
//! Needs `RIVET_ENGINE_BINARY_PATH`, `TARTAN_FIXTURE_PACKAGE`, `TARTAN_MODULE_SOURCE`,
//! `CUE_REGISTRY` and `CUE_BIN` (see `scripts/e2e.sh`).

mod common;

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use common::{Forge, PLAIN_MODULE, package};
use serde_json::{Value, json};
use tracing::field::{Field, Visit};
use tracing_subscriber::layer::{Context, SubscriberExt};

const FIXTURE: &str = "tartan.fixture";
const REPO: &str = "/-/api/tree/mono/-";

/// How often each actor was called and each transaction ran, by name.
static STEPS: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

fn steps() -> BTreeMap<String, usize> {
    STEPS.lock().expect("steps").clone()
}

/// What `after` has more than `before`.
fn since(before: &BTreeMap<String, usize>) -> BTreeMap<String, usize> {
    let mut steps = steps();
    for (step, count) in before {
        if let Some(now) = steps.get_mut(step) {
            *now -= count;
        }
    }
    steps.retain(|_, count| *count > 0);
    steps
}

struct Count;

#[derive(Default)]
struct Named(BTreeMap<&'static str, String>);

impl Visit for Named {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name(), value.to_owned());
    }

    fn record_debug(&mut self, _field: &Field, _value: &dyn std::fmt::Debug) {}
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Count {
    fn on_new_span(
        &self,
        span: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: Context<'_, S>,
    ) {
        let kind = span.metadata().name();
        if !matches!(kind, "actor.call" | "sqlite.tx") {
            return;
        }
        let mut named = Named::default();
        span.record(&mut named);
        let name = |field| named.0.get(field).map_or("", String::as_str);
        let step = format!(
            "{kind} {}/{}{}",
            name("actor"),
            name("action"),
            name("tx_name")
        );
        *STEPS.lock().expect("steps").entry(step).or_default() += 1;
    }
}

/// `count` projects, each with the fixture at `version`.
async fn push(forge: &Forge, count: usize, version: &str) -> String {
    let mut files = vec![
        ("cue.mod/module.cue".to_owned(), PLAIN_MODULE.to_owned()),
        (
            "tartan.cue".to_owned(),
            format!(
                "package tartan\nprojects: extensions: \"{FIXTURE}\": version: \"{version}\"\n"
            ),
        ),
    ];
    for i in 0..count {
        files.push((
            format!("p/p{i:03}/env.cue"),
            format!("package cuenv\n\nname: \"p{i:03}\"\n"),
        ));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect();
    forge.push_files("mono", &files).await
}

/// Pushes, waits until the projects are applied, and returns the steps that took. The calls of
/// the test itself are not among them.
async fn applied(forge: &Forge, count: usize, version: &str) -> BTreeMap<String, usize> {
    let before = steps();
    let started = Instant::now();
    let sha = push(forge, count, version).await;
    let pushed = started.elapsed();
    forge
        .until(
            "the projects are applied",
            async || Value::from(forge.received("indexed").await),
            |events| {
                events
                    .as_array()
                    .is_some_and(|events| events.iter().any(|e| e["data"]["sha"] == sha.as_str()))
            },
        )
        .await;
    println!(
        "{count} projects at {version}: applied {:?} after the push of {pushed:?}",
        started.elapsed().saturating_sub(pushed)
    );
    let mut steps = since(&before);
    steps.retain(|step, _| !step.contains("/received") && !step.contains("sqlite.tx forge/"));
    steps
}

fn extension_steps(steps: &BTreeMap<String, usize>) -> Vec<&String> {
    steps
        .keys()
        .filter(|step| step.contains(" extension/"))
        .collect()
}

/// The installation of each project, by the project's name.
async fn installations(forge: &Forge) -> BTreeMap<String, Value> {
    let (status, projects) = forge.get(&format!("{REPO}/projects")).await;
    assert_eq!(status, 200, "{projects}");
    let list = projects.as_array().or(projects["projects"].as_array());
    list.expect("projects")
        .iter()
        .map(|project| {
            let name = project["name"].as_str().expect("a name").to_owned();
            (name, project["installations"][0].clone())
        })
        .collect()
}

/// How many `x.tartan.fixture.seen` each installation emitted for the ref `at`.
async fn heard(forge: &Forge) -> BTreeMap<String, usize> {
    let mut heard = BTreeMap::new();
    let mut after = 0;
    loop {
        let path = format!("/-/api/subscribers/emitted/events?after={after}&limit=100");
        let (_, page) = forge.get(&path).await;
        let page = page.as_array().cloned().unwrap_or_default();
        let Some(last) = page.last() else {
            return heard;
        };
        after = last["position"].as_u64().expect("a position");
        for received in &page {
            let source = received["event"]["source"].as_str().unwrap_or_default();
            let id = source.trim_start_matches("extension:").to_owned();
            *heard.entry(id).or_default() += 1;
        }
    }
}

async fn until_heard(forge: &Forge, times: usize, installations: usize, within: Duration) {
    let started = Instant::now();
    loop {
        let heard = heard(forge).await;
        let done = heard.values().filter(|count| **count >= times).count();
        if done == installations {
            println!(
                "event {times} heard by {done} after {:?}",
                started.elapsed()
            );
            assert!(heard.values().all(|count| *count == times), "{heard:?}");
            return;
        }
        assert!(
            started.elapsed() < within,
            "only {done} of {installations} heard event {times}: {heard:?}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs TARTAN_FIXTURE_PACKAGE, the module source and a Rivet engine; run scripts/e2e.sh"]
async fn a_push_changes_every_project_at_once() {
    let shown = tracing_subscriber::fmt::layer().with_test_writer();
    let filter = tracing_subscriber::filter::EnvFilter::new("warn");
    let counted = tracing_subscriber::filter::EnvFilter::new("info");
    tracing::subscriber::set_global_default(
        tracing_subscriber::registry()
            .with(tracing_subscriber::Layer::with_filter(shown, filter))
            .with(tracing_subscriber::Layer::with_filter(Count, counted)),
    )
    .expect("the first subscriber");
    let fixture = package("TARTAN_FIXTURE_PACKAGE");
    let forge = Forge::start("many-projects-test").await;
    for (name, pattern) in [("indexed", "projects.indexed"), ("emitted", "x.>")] {
        let (status, _) = forge
            .put(
                &format!("/-/api/subscribers/{name}"),
                json!({"pattern": pattern}),
            )
            .await;
        assert_eq!(status, 204);
    }
    forge
        .ok("/-/api/tree", json!({"kind": "repo", "slug": "mono"}))
        .await;
    // The first two versions register for nothing, so only a push itself could call them.
    let mut manifest = fixture.manifest.raw.clone();
    for (version, events) in [
        ("0.1.0", json!([])),
        ("0.2.0", json!([])),
        ("0.3.0", json!([{"event": "ref.updated"}])),
    ] {
        manifest["version"] = json!(version);
        manifest["subscribe"] = events;
        forge.modules.publish(&fixture, &manifest, None).await;
    }
    forge.sync().await;

    // Ten projects and a hundred take the same steps, and none of them is a call to an extension.
    let few = applied(&forge, 10, "0.1.0").await;
    let many = applied(&forge, 100, "0.1.0").await;
    let upgraded = applied(&forge, 100, "0.2.0").await;
    for steps in [&few, &many, &upgraded] {
        assert!(extension_steps(steps).is_empty(), "{steps:#?}");
        let stored = steps
            .iter()
            .find(|(step, _)| step.ends_with("/apply_projects"));
        assert_eq!(stored.map(|(_, count)| *count), Some(1), "{steps:#?}");
    }
    let calls = |steps: &BTreeMap<String, usize>| steps.values().sum::<usize>();
    println!(
        "steps: {} for 10 projects, {} for 100",
        calls(&few),
        calls(&many)
    );
    println!("{many:#?}");
    assert!(calls(&many) <= calls(&few) + 5, "{few:#?} {many:#?}");

    let installed = installations(&forge).await;
    assert_eq!(installed.len(), 100);
    assert!(installed.values().all(|i| i["version"] == "0.2.0"));

    // The push that lists an event is not itself such an event for them.
    applied(&forge, 100, "0.3.0").await;
    // An event reaches each of them once.
    let zero = "0".repeat(40);
    forge
        .push_ref("mono", "refs/heads/one", &zero, &"a".repeat(40))
        .await;
    until_heard(&forge, 1, 100, Duration::from_secs(60)).await;

    // Also those whose actor stops at some step on the way, and forgets what is not stored.
    let ids: Vec<&str> = installed
        .values()
        .filter_map(|installation| installation["installation_id"].as_str())
        .collect();
    let crashes = [
        "told",
        "planned",
        "fetched",
        "stored",
        "handled",
        "committed",
    ];
    for (id, step) in ids.iter().zip(crashes) {
        tartan_forge::faults::arm(id, step);
    }
    forge
        .push_ref("mono", "refs/heads/two", &zero, &"b".repeat(40))
        .await;
    until_heard(&forge, 2, 100, Duration::from_secs(150)).await;
    assert!(tartan_forge::faults::armed().is_empty());

    forge.stop().await;
}
