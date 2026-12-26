//! The Environments tab.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, SlotContext, context, host};

use crate::may_approve;
use crate::model::{self, Attempt, Environment, short_ref};
use crate::store::{self, Listed};

const EXAMPLE: &str = r#"extensions: "environments.tartan.rawkode.academy": {
	version: "0.3.0"
	settings: environments: production: hosts: ["api.cloudflare.com"]
}"#;

const BUILDS: &str = "cuenv-build.tartan.rawkode.academy";

/// Rows of an environment's history.
const HISTORY: i64 = 20;

fn status(state: &str) -> (&'static str, Tone) {
    match state {
        "queued" => ("Waiting", Tone::Warning),
        "dispatching" => ("Starting", Tone::Info),
        "running" => ("Running", Tone::Info),
        "cancelling" => ("Cancelling", Tone::Warning),
        "passed" => ("Passed", Tone::Success),
        "passed_no_work" => ("Nothing to run", Tone::Success),
        "failed" => ("Failed", Tone::Danger),
        "report_invalid" => ("Invalid report", Tone::Danger),
        "timed_out" => ("Timed out", Tone::Danger),
        "infra_error" => ("Infrastructure error", Tone::Warning),
        "superseded" => ("Superseded", Tone::Muted),
        _ => ("Cancelled", Tone::Muted),
    }
}

/// The pipeline, as a link to its run.
fn pipeline(base: Option<&str>, attempt: &Attempt) -> Value {
    let name = format!("{} / {}", attempt.project, attempt.pipeline);
    match base {
        Some(base) => ui::link(name, format!("{base}/x/{BUILDS}/{}", attempt.run_id)),
        None => ui::text(name),
    }
}

fn commit(base: Option<&str>, attempt: &Attempt) -> Value {
    let short: String = attempt.sha.chars().take(7).collect();
    match base {
        Some(base) => ui::link(short, format!("{base}/change/{}", attempt.sha)),
        None => ui::mono(short),
    }
}

fn rules(environment: &Environment) -> Vec<Value> {
    let mut facts = vec![
        (
            "Branches".to_owned(),
            ui::mono(environment.branches.join(", ")),
        ),
        (
            "Approval".to_owned(),
            ui::text(if environment.approval {
                "A person approves each run"
            } else {
                "Not needed"
            }),
        ),
    ];
    if !environment.hosts.is_empty() {
        facts.push((
            "Also reaches".to_owned(),
            ui::mono(environment.hosts.join(", ")),
        ));
    }
    for (tag, rule) in &environment.tags {
        facts.push((
            "Release tag".to_owned(),
            ui::row(vec![
                ui::mono(format!("{}:{tag}", rule.image)),
                ui::text_toned("follows", Tone::Muted),
                ui::text(format!("{} / {}", rule.project, rule.pipeline)),
            ]),
        ));
    }
    vec![ui::kv(facts)]
}

fn waiting(base: Option<&str>, listed: &Listed, buttons: bool) -> Value {
    let attempt = &listed.attempt;
    let mut row = vec![
        pipeline(base, attempt),
        commit(base, attempt),
        ui::text_toned(attempt.detail.as_deref().unwrap_or("queued"), Tone::Muted),
    ];
    // What a person approves includes what somebody chose for the run.
    row.extend(
        attempt
            .inputs
            .iter()
            .map(|(name, value)| ui::mono(format!("{name}: {value}"))),
    );
    if buttons && listed.undecided() {
        let payload = Some(json!({"attempt": attempt.attempt_id}));
        row.push(ui::button(
            "Approve",
            ui::action("approve", payload.clone(), None),
            None,
        ));
        row.push(ui::button(
            "Reject",
            ui::action("reject", payload, Some("Cancel this run?")),
            Some(Tone::Danger),
        ));
    }
    ui::row(row)
}

/// One run of the history: how it went, when, and who had a hand in it.
fn past(base: Option<&str>, listed: &Listed) -> ui::Moment {
    let attempt = &listed.attempt;
    let (label, tone) = status(&attempt.state);
    let mut body = vec![
        pipeline(base, attempt),
        commit(base, attempt),
        ui::text_toned(short_ref(&attempt.ref_name), Tone::Muted),
    ];
    if let Some(account) = &attempt.requested_by {
        body.push(ui::text_toned("run again by", Tone::Muted));
        body.push(ui::person(account));
    }
    if let Some(verdict) = &listed.verdict {
        body.push(ui::text_toned(
            if verdict.approved {
                "approved by"
            } else {
                "rejected by"
            },
            Tone::Muted,
        ));
        body.push(ui::person(&verdict.account));
    }
    ui::Moment {
        time: u64::try_from(attempt.completed_ms.unwrap_or(attempt.created_ms)).unwrap_or_default(),
        text: label.to_owned(),
        tone: Some(tone),
        body: Some(ui::row(body)),
        ..Default::default()
    }
}

fn section(
    base: Option<&str>,
    name: &str,
    environment: Option<&Environment>,
    approver: bool,
) -> Result<Value, Error> {
    let mut nodes = match environment {
        Some(environment) => rules(environment),
        None => vec![ui::text_toned(
            "No longer in this repository's tartan.cue, so nothing may use it.",
            Tone::Muted,
        )],
    };
    let queued = store::waiting(name)?;
    if !queued.is_empty() {
        let buttons = approver && environment.is_some_and(|environment| environment.approval);
        nodes.push(ui::heading("Waiting", 4));
        nodes.extend(queued.iter().map(|listed| waiting(base, listed, buttons)));
    }
    let live = store::live(name)?;
    if !live.is_empty() {
        nodes.push(ui::heading("Live", 4));
        nodes.push(ui::table(
            &["Pipeline", "Commit", "Branch"],
            live.iter()
                .map(|listed| {
                    let attempt = &listed.attempt;
                    vec![
                        pipeline(base, attempt),
                        commit(base, attempt),
                        ui::text(short_ref(&attempt.ref_name)),
                    ]
                })
                .collect(),
        ));
    }
    let history = store::newest(Some(name), HISTORY)?;
    nodes.push(ui::heading("History", 4));
    nodes.push(if history.is_empty() {
        ui::text_toned("Nothing has run here yet.", Tone::Muted)
    } else {
        // Newest last, as timelines read.
        ui::timeline(
            history
                .iter()
                .rev()
                .map(|listed| past(base, listed))
                .collect(),
        )
    });
    Ok(ui::section(name, nodes))
}

pub fn tab(ctx: &SlotContext) -> Result<Value, Error> {
    let environments = match model::configured(&host::config()) {
        Ok(environments) => environments,
        Err(problem) => {
            return Ok(ui::alert(
                Tone::Danger,
                "These settings are not valid, so nothing may start in any environment",
                Some(ui::text(problem)),
            ));
        }
    };
    let base = context::base_path(ctx, false);
    let approver = may_approve(ctx);
    let mut sections = environments
        .iter()
        .map(|(name, environment)| section(base.as_deref(), name, Some(environment), approver))
        .collect::<Result<Vec<_>, _>>()?;
    for name in store::names()? {
        if !environments.contains_key(&name) {
            sections.push(section(base.as_deref(), &name, None, false)?);
        }
    }
    if sections.is_empty() {
        return Ok(ui::stack(vec![
            ui::empty(
                "No environments yet",
                Some(
                    "Name one in this repository's tartan.cue. A pipeline that asks for an environment waits until its settings let it start.",
                ),
            ),
            ui::code(EXAMPLE, Some("cue")),
        ]));
    }
    Ok(ui::stack(sections))
}
