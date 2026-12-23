//! The card in the repository's settings, and what the `status` tool answers.

use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};
use tartan_ext::{Error, git, host};

use crate::model::{Mirror, Record, State};
use crate::store::{self, Listed};

const EXAMPLE: &str = r#"extensions: "mirrors.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: mirrors: github: url: "git@github.com:acme/web.git"
}"#;

fn tone(state: State) -> Tone {
    match state {
        State::Pending => Tone::Muted,
        State::Synced => Tone::Success,
        State::Diverged => Tone::Warning,
        State::Blocked | State::Failed => Tone::Danger,
    }
}

fn label(state: State) -> &'static str {
    match state {
        State::Pending => "Not pushed yet",
        State::Synced => "In step",
        State::Diverged => "Diverged",
        State::Blocked => "Blocked",
        State::Failed => "Failed",
    }
}

/// What the `status` tool answers for one mirror.
pub fn status(listed: &Listed) -> Result<Value, Error> {
    let mut status = json!(listed.record);
    status["name"] = json!(listed.name);
    match &listed.settings {
        Ok(mirror) => {
            status["push"] = json!(mirror.push);
            status["branches"] = json!(mirror.branches());
            status["deploy_key"] = json!(git::deploy_key(&listed.name)?);
        }
        Err(problem) => {
            status["state"] = json!(State::Failed);
            status["detail"] = json!(problem);
        }
    }
    Ok(status)
}

fn short(ref_name: &str) -> &str {
    ref_name
        .strip_prefix("refs/heads/")
        .or_else(|| ref_name.strip_prefix("refs/"))
        .unwrap_or(ref_name)
}

fn key(name: &str) -> Vec<Value> {
    let payload = Some(json!({"mirror": name}));
    match git::deploy_key(name) {
        Ok(Some(key)) => vec![
            ui::label("Deploy key"),
            ui::code(key, None),
            ui::text_toned(
                "Add this key to the mirror as a deploy key with write access.",
                Tone::Muted,
            ),
        ],
        Ok(None) => vec![
            ui::label("Deploy key"),
            ui::row(vec![ui::button(
                "Create deploy key",
                ui::action("create_key", payload, None),
                None,
            )]),
        ],
        Err(error) => vec![ui::alert(
            Tone::Danger,
            "The deploy key could not be read",
            Some(ui::text(format!("{error:?}"))),
        )],
    }
}

fn times(record: &Record) -> Option<Value> {
    let mut moments = Vec::new();
    if let Some(time) = record.synced_ms {
        moments.push(ui::Moment {
            time,
            text: "Last in step".into(),
            tone: Some(Tone::Success),
            ..Default::default()
        });
    }
    if let Some(time) = record.attempted_ms
        && record.state != State::Synced
    {
        moments.push(ui::Moment {
            time,
            text: "Last attempt".into(),
            tone: Some(tone(record.state)),
            ..Default::default()
        });
    }
    (!moments.is_empty()).then(|| ui::timeline(moments))
}

fn card(name: &str, mirror: &Mirror, record: &Record) -> Value {
    let mut head = vec![
        ui::badge(label(record.state), tone(record.state)),
        ui::mono(&mirror.url),
    ];
    if record.pushing(host::now_ms()) {
        head.push(ui::text_toned("Pushing…", Tone::Muted));
    }
    let (push, meaning) = mirror.push.describe();
    let mut nodes = vec![
        ui::row(head),
        ui::text_toned(
            format!("Branches: {}", mirror.branches().join(", ")),
            Tone::Muted,
        ),
        ui::text_toned(format!("{push}: {meaning}"), Tone::Muted),
    ];
    if let Some(detail) = &record.detail {
        nodes.push(ui::text(detail));
    }
    if !record.refused.is_empty() {
        nodes.push(ui::table(
            &["Refused", "Why"],
            record
                .refused
                .iter()
                .map(|refused| vec![ui::mono(short(&refused.name)), ui::text(&refused.reason)])
                .collect(),
        ));
    }
    if !record.remote.is_empty() {
        nodes.push(ui::code(record.remote.join("\n"), None));
    }
    nodes.extend(times(record));
    nodes.extend(key(name));
    nodes.push(ui::row(vec![ui::button(
        "Push now",
        ui::action("push", Some(json!({"mirror": name})), None),
        Some(Tone::Muted),
    )]));
    ui::section(name, nodes)
}

pub fn settings() -> Result<Value, Error> {
    let mirrors = store::list()?;
    if mirrors.is_empty() {
        return Ok(ui::stack(vec![
            ui::empty(
                "No mirrors yet",
                Some(
                    "Name one in this repository's tartan.cue. Its host is the only one Tartan pushes to.",
                ),
            ),
            ui::code(EXAMPLE, Some("cue")),
        ]));
    }
    let cards = mirrors
        .iter()
        .map(|listed| match &listed.settings {
            Ok(mirror) => card(&listed.name, mirror, &listed.record),
            Err(problem) => ui::section(
                &listed.name,
                vec![ui::alert(
                    Tone::Danger,
                    "These settings are not valid",
                    Some(ui::text(problem)),
                )],
            ),
        })
        .collect();
    Ok(ui::stack(cards))
}
