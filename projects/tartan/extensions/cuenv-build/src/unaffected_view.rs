//! How [`crate::unaffected`] shows: the page that compares its answers with what cuenv then ran,
//! and what a run's own page says about it.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Moment, Tone};
use tartan_ext::{Error, SlotContext, context};

use crate::run::{Run, duration_ms};
use crate::unaffected::{self, Numbers, Proposal, Watched, explain};

/// Where the page is, below this extension's own.
pub const ROUTE: &str = "unaffected";

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn commit(ctx: &SlotContext, sha: &str) -> Value {
    match context::base_path(ctx, false) {
        Some(base) => ui::link(short(sha), format!("{base}/change/{sha}")),
        None => ui::mono(short(sha)),
    }
}

/// The page: the numbers of each pipeline that the setting names, and its last answers.
pub fn page(ctx: &SlotContext) -> Result<Value, Error> {
    let mut back = ui::link("All builds", ".");
    back["icon"] = json!("arrow-left");
    let mut nodes = vec![
        ui::row(vec![back]),
        ui::heading("Runs with nothing to do", 2),
    ];
    let watched = unaffected::watched()?;
    if watched.is_empty() {
        nodes.push(ui::empty(
            "No pipeline is watched",
            Some("The setting `unaffected` of the repository's Cuenv Build names the pipelines."),
        ));
    }
    for Watched { numbers, recent } in &watched {
        nodes.extend(pipeline(ctx, numbers, recent));
    }
    Ok(ui::stack(nodes))
}

#[allow(clippy::cast_precision_loss)]
fn stat(label: &str, value: i64) -> Value {
    ui::stat(label, value as f64)
}

fn pipeline(ctx: &SlotContext, numbers: &Numbers, recent: &[Proposal]) -> Vec<Value> {
    let name = format!("{} / {}", numbers.project, numbers.pipeline);
    let mode = match numbers.mode {
        "skip" => "Runs with nothing to do pass without a machine; one in ten still gets one.",
        _ => "Every run gets its machine. These are the answers it would have had.",
    };
    let mut nodes = vec![ui::heading(&name, 3), ui::text_toned(mode, Tone::Muted)];
    if let Some(since) = numbers.since_ms {
        nodes.push(ui::timeline(vec![Moment {
            time: u64::try_from(since).unwrap_or_default(),
            text: "Counted from here, when the setting last changed".to_owned(),
            ..Default::default()
        }]));
    }
    if numbers.wrong > 0 {
        nodes.push(ui::alert(
            Tone::Danger,
            &format!(
                "{} of {} answers were wrong: cuenv had something to run.",
                numbers.wrong, numbers.proposed
            ),
            None,
        ));
    }
    nodes.push(ui::row(vec![
        stat("Runs", numbers.asked),
        stat("Nothing to do", numbers.proposed),
        stat("Confirmed", numbers.confirmed),
        stat("Wrong", numbers.wrong),
        stat("Missed", numbers.missed),
        stat("No answer", numbers.unanswered),
        stat("Tested commit without a list", numbers.no_manifest),
    ]));
    let fact = |name: &str, text: String| (name.to_owned(), ui::text(text));
    nodes.push(ui::kv(vec![
        fact(
            "Time to answer",
            format!(
                "{} ms on average, {} ms at most",
                numbers.answer_ms, numbers.slowest_answer_ms
            ),
        ),
        fact(
            "Machine time",
            format!(
                "{}, of which {} for runs with nothing to do",
                duration_ms(numbers.machine_ms),
                duration_ms(numbers.spare_machine_ms)
            ),
        ),
        fact(
            "Wait for a machine",
            format!(
                "{} on average, {} for runs with nothing to do",
                duration_ms(numbers.wait_ms),
                duration_ms(numbers.spare_wait_ms)
            ),
        ),
    ]));
    if !recent.is_empty() {
        let rows = recent.iter().map(|proposal| row(ctx, proposal)).collect();
        nodes.push(ui::table(
            &["Run", "Compared with", "Answer", "Why", "cuenv ran"],
            rows,
        ));
    }
    nodes
}

fn row(ctx: &SlotContext, proposal: &Proposal) -> Vec<Value> {
    let answer = match proposal.proposal.as_deref() {
        Some("nothing_to_do") => ui::text("Nothing to do"),
        Some(_) => ui::text("Needs a machine"),
        None => ui::text_toned("None", Tone::Warning),
    };
    let answer = match proposal.verdict {
        Some("wrong") => ui::row(vec![answer, ui::badge("Wrong", Tone::Danger)]),
        Some("missed") => ui::row(vec![answer, ui::badge("Missed", Tone::Warning)]),
        Some(_) => ui::row(vec![answer, ui::badge("Right", Tone::Success)]),
        None => answer,
    };
    vec![
        ui::link(short(&proposal.head_sha), &*proposal.run_id),
        proposal
            .base_sha
            .as_deref()
            .map_or_else(|| ui::text(""), |sha| commit(ctx, sha)),
        answer,
        ui::text(&*proposal.why),
        ui::text_toned(proposal.tasks.join(", "), Tone::Muted),
    ]
}

/// What a run's page says about it: nothing, unless this extension answered.
pub fn of_run(ctx: &SlotContext, run: &Run) -> Vec<Value> {
    let Some(said) = unaffected::said(run) else {
        return Vec::new();
    };
    let evidence = &said["evidence"];
    let text = |name: &str| evidence[name].as_str().filter(|text| !text.is_empty());
    let (Some(proposal), Some(reason)) = (text("proposal"), text("reason")) else {
        return Vec::new();
    };
    let why = explain(reason, text("detail").unwrap_or_default(), text("base_sha"));
    let line = match (said["answer"].as_str(), proposal) {
        (Some("nothing_to_do"), _) => format!("Nothing to run: {why}."),
        (_, "nothing_to_do") => match text("machine_because") {
            Some(because) => format!(
                "Nothing to run: {why}. It ran because {}.",
                explain(because, "", None)
            ),
            None => format!("Nothing to run: {why}. It ran because this is only being watched."),
        },
        _ => format!("It needs a machine: {why}."),
    };
    let mut facts = Vec::new();
    if let (Some(sha), Some(run_id)) = (text("base_sha"), text("base_run_id")) {
        let tested = ui::row(vec![commit(ctx, sha), ui::link("its run", run_id)]);
        facts.push(("Tested commit".to_owned(), tested));
    }
    for (name, field) in [
        ("What it reads, SHA-256", "manifest"),
        ("Build image", "runner_image"),
        ("cuenv", "cuenv_pin"),
        ("Build policy", "policy_revision"),
    ] {
        if let Some(value) = text(field) {
            facts.push((name.to_owned(), ui::mono(value)));
        }
    }
    vec![
        ui::heading("Does it have anything to do?", 3),
        ui::text(line),
        ui::kv(facts),
    ]
}
