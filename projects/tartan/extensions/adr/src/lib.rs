//! Architecture decision records, read from the repository's default branch.
//!
//! Records stay in Git as numbered Markdown files. The extension decides where
//! to look and which statuses a record may have; the web reads the files with
//! the viewer's permissions and shows each record's status, owners and date.
use tartan_ext::serde_json::Value;
use tartan_ext::ui::{self, DecisionLog, DecisionStatus, Tone};
use tartan_ext::{Error, Extension, Json, SlotContext, export};

/// Where adr-tools, MADR and Log4brains keep records, most common first.
const DIRECTORIES: &[&str] = &[
    "docs/adr",
    "docs/decisions",
    "doc/adr",
    "docs/architecture/decisions",
    "adr",
    "decisions",
];

/// MADR's lifecycle, which adr-tools' statuses are a subset of.
const STATUSES: &[(&str, &str, Tone)] = &[
    ("proposed", "Proposed", Tone::Info),
    ("accepted", "Accepted", Tone::Success),
    ("rejected", "Rejected", Tone::Danger),
    ("deprecated", "Deprecated", Tone::Warning),
    ("superseded", "Superseded", Tone::Muted),
];

struct Adr;

/// The installation's settings, after checking them.
#[derive(Debug, PartialEq)]
struct Settings {
    path: Option<String>,
    statuses: Vec<(String, String, Tone)>,
    require_owner: bool,
}

/// A repository-relative directory: no leading or trailing slash, no `.` or
/// `..` segments.
fn relative(path: &str) -> Option<String> {
    let path = path.trim().trim_matches('/');
    let ok = !path.is_empty()
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != ".." && !s.contains('\\'));
    ok.then(|| path.to_string())
}

fn tone(name: &str) -> Option<Tone> {
    Some(match name {
        "neutral" => Tone::Neutral,
        "info" => Tone::Info,
        "success" => Tone::Success,
        "warning" => Tone::Warning,
        "danger" => Tone::Danger,
        "muted" => Tone::Muted,
        _ => return None,
    })
}

fn title_case(value: &str) -> String {
    let mut chars = value.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().collect::<String>() + &chars.as_str().replace('-', " ")
    })
}

fn settings(config: &Value) -> Result<Settings, String> {
    let path = match config.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) => Some(relative(p).ok_or_else(|| {
            format!("settings.path {p:?} is not a directory inside the repository")
        })?),
        Some(_) => return Err("settings.path must be a string".into()),
    };
    let statuses = match config.get("statuses") {
        None | Some(Value::Null) => STATUSES
            .iter()
            .map(|(v, l, t)| (v.to_string(), l.to_string(), *t))
            .collect(),
        Some(Value::Array(list)) if !list.is_empty() => {
            let mut out: Vec<(String, String, Tone)> = Vec::new();
            for status in list {
                let value = status["value"]
                    .as_str()
                    .map(|v| v.trim().to_lowercase())
                    .filter(|v| !v.is_empty())
                    .ok_or("each of settings.statuses needs a value")?;
                if out.iter().any(|(v, _, _)| *v == value) {
                    return Err(format!("settings.statuses lists {value:?} twice"));
                }
                let label = status["label"]
                    .as_str()
                    .map_or_else(|| title_case(&value), str::to_string);
                let tone = match status["tone"].as_str() {
                    None => Tone::Neutral,
                    Some(t) => tone(t).ok_or_else(|| format!("unknown tone {t:?}"))?,
                };
                out.push((value, label, tone));
            }
            out
        }
        Some(_) => return Err("settings.statuses must be a list of statuses".into()),
    };
    let require_owner = match config.get("requireOwner") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("settings.requireOwner must be true or false".into()),
    };
    Ok(Settings {
        path,
        statuses,
        require_owner,
    })
}

/// The directories to look in, under the installation's cuenv project root.
fn paths(root: &str, settings: &Settings) -> Vec<String> {
    let prefix = |p: &str| {
        if root.is_empty() {
            p.to_string()
        } else {
            format!("{root}/{p}")
        }
    };
    match &settings.path {
        Some(path) => vec![prefix(path)],
        None => DIRECTORIES.iter().map(|d| prefix(d)).collect(),
    }
}

fn page(ctx: &SlotContext, config: &Value) -> Result<Value, Error> {
    let settings = match settings(config) {
        Ok(s) => s,
        Err(problem) => {
            return Ok(ui::doc(ui::alert(
                Tone::Danger,
                "Invalid decision record settings",
                Some(ui::text(problem)),
            )));
        }
    };
    // The forge supplies the installation's cuenv project, if any.
    let extra = ctx
        .extra
        .as_deref()
        .map(tartan_ext::parse_json)
        .transpose()?;
    let root = extra
        .as_ref()
        .and_then(|v| v["project"]["root"].as_str())
        .and_then(relative)
        .unwrap_or_default();
    let paths = paths(&root, &settings);
    let statuses: Vec<DecisionStatus> = settings
        .statuses
        .iter()
        .map(|(value, label, tone)| DecisionStatus {
            value,
            label,
            tone: *tone,
        })
        .collect();
    let selected = tartan_ext::route_param(ctx, "record").filter(|s| !s.is_empty());
    Ok(ui::doc(ui::decision_log(&DecisionLog {
        title: "Decisions",
        paths: &paths,
        statuses: &statuses,
        require_owner: settings.require_owner,
        selected,
    })))
}

impl Extension for Adr {
    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        if renderer != "log" {
            return Err(Error::not_found(format!("renderer {renderer}")));
        }
        Ok(page(&ctx, &tartan_ext::host::config())?.to_string())
    }
}

export!(Adr);

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use tartan_ext::serde_json::json;

    fn context(route: Option<&str>, root: Option<&str>) -> SlotContext {
        let mut ctx = SlotContext {
            slot: None,
            contribution: None,
            node: "n".into(),
            repo: None,
            git_ref: None,
            path: None,
            entity: None,
            viewer: None,
            rights: vec!["read".into()],
            route: Vec::new(),
            mode: tartan_ext::InstallMode::Enforce,
            extra: None,
        };
        if let Some(r) = route {
            ctx.route = vec![("record".into(), r.into())];
        }
        if let Some(r) = root {
            ctx.extra = Some(json!({ "project": { "name": "p", "root": r } }).to_string());
        }
        ctx
    }

    #[test]
    fn defaults_look_in_the_usual_directories() {
        let doc = page(&context(None, None), &json!({})).unwrap();
        let log = &doc["root"];
        assert_eq!(log["t"], "decisionLog");
        assert_eq!(log["paths"][0], "docs/adr");
        assert_eq!(log["paths"].as_array().unwrap().len(), DIRECTORIES.len());
        assert_eq!(
            log["statuses"][1],
            json!({ "value": "accepted", "label": "Accepted", "tone": "success" })
        );
        assert_eq!(log["requireOwner"], true);
        assert!(log.get("selected").is_none());
    }

    #[test]
    fn a_project_installation_reads_under_its_root() {
        let doc = page(
            &context(Some("7"), Some("projects/tartan/")),
            &json!({ "path": "/docs/decisions/" }),
        )
        .unwrap();
        assert_eq!(
            doc["root"]["paths"],
            json!(["projects/tartan/docs/decisions"])
        );
        assert_eq!(doc["root"]["selected"], "7");
    }

    #[test]
    fn settings_choose_statuses_and_relax_owners() {
        let config = json!({
            "statuses": [{ "value": "Draft" }, { "value": "approved", "label": "Signed off", "tone": "success" }],
            "requireOwner": false,
        });
        let s = settings(&config).unwrap();
        assert_eq!(
            s.statuses,
            vec![
                ("draft".into(), "Draft".into(), Tone::Neutral),
                ("approved".into(), "Signed off".into(), Tone::Success),
            ]
        );
        assert!(!s.require_owner);
    }

    #[test]
    fn invalid_settings_render_an_alert() {
        for config in [
            json!({ "path": "../secrets" }),
            json!({ "path": "docs/./adr" }),
            json!({ "path": 3 }),
            json!({ "statuses": [] }),
            json!({ "statuses": [{ "value": "a" }, { "value": "A" }] }),
            json!({ "statuses": [{ "value": "a", "tone": "loud" }] }),
            json!({ "requireOwner": "yes" }),
        ] {
            let doc = page(&context(None, None), &config).unwrap();
            assert_eq!(doc["root"]["t"], "alert", "{config}");
        }
    }
}
