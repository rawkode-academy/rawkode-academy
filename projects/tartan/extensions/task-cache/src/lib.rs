//! A repository's shared cuenv task cache. The manifest maps the Bazel HTTP address
//! spaces onto the host's bounded object and record stores.

use serde::Deserialize;
use tartan_ext::serde_json::{self, Value};
use tartan_ext::{Error, Extension, Json, SlotContext, export, host, ui};

struct TaskCache;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Push {
    branches: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    max_bytes: u64,
    #[serde(default)]
    push: Push,
}

fn settings(value: Value) -> Result<Settings, Error> {
    let config: Settings = serde_json::from_value(value)
        .map_err(|_| Error::invalid("set max_bytes and optionally push.branches"))?;
    if !(1..=34_359_738_368).contains(&config.max_bytes) {
        return Err(Error::invalid(
            "max_bytes must be between 1 and 34359738368",
        ));
    }
    if config.push.branches.iter().any(|branch| {
        branch.is_empty() || branch.contains(['*', ':']) || branch.contains(char::is_whitespace)
    }) {
        return Err(Error::invalid("push.branches takes whole branch names"));
    }
    Ok(config)
}

fn page(path: &str, config: &Settings) -> Value {
    let url = format!("/-/task-cache/{path}");
    let who = if config.push.branches.is_empty() {
        "Read only. No branches can publish results.".to_owned()
    } else {
        format!(
            "Only push jobs on these branches can upload results. {}",
            config.push.branches.join(", ")
        )
    };
    ui::doc(ui::stack(vec![
        ui::heading("Task cache", 1),
        ui::text(format!(
            "The cache retains up to {} bytes. The oldest entries leave first.",
            config.max_bytes
        )),
        ui::text(who),
        ui::heading("Read from cuenv", 2),
        ui::text(
            "Replace <forge> with this server's hostname. The token needs read access to this repository.",
        ),
        ui::code(
            format!(
                "cache: remote: {{\n    protocol: \"http\"\n    endpoint: \"https://<forge>{url}\"\n    auth: bearerTokenEnv: \"TARTAN_CACHE_TOKEN\"\n    upload: false\n}}"
            ),
            Some("cue"),
        ),
        ui::text(
            "Choose cache.mode on each cacheable task. Publishers need strict confinement, network disabled and a job token for this endpoint.",
        ),
    ]))
}

impl Extension for TaskCache {
    fn init() -> Result<(), Error> {
        settings(host::config()).map(|_| ())
    }

    fn render(renderer: String, _ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        if renderer != "cache" {
            return Err(Error::not_found(format!("renderer {renderer}")));
        }
        let installation = host::installation();
        let path = installation["repositoryPath"]
            .as_str()
            .ok_or_else(|| Error::unavailable("repository path is missing"))?;
        Ok(page(path, &settings(host::config())?).to_string())
    }
}

export!(TaskCache);

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_ext::serde_json::json;

    #[test]
    fn uploads_need_capacity_and_an_explicit_branch() {
        for bad in [
            json!({}),
            json!({"max_bytes":0}),
            json!({"max_bytes":34_359_738_369_u64}),
            json!({"max_bytes":4,"push":{"branches":["*"]}}),
            json!({"max_bytes":4,"push":{"branch":"main"}}),
        ] {
            assert!(settings(bad).is_err());
        }
        let config = settings(json!({"max_bytes":4096})).expect("settings");
        let doc = page("org/child/repo", &config).to_string();
        assert!(doc.contains("Read only"));
        assert!(doc.contains("/-/task-cache/org/child/repo"));
        assert!(doc.contains("upload: false"));
    }

    #[test]
    fn names_the_branches_in_the_policy() {
        let config = settings(json!({"max_bytes":4096,"push":{"branches":["main","release/1"]}}))
            .expect("settings");
        assert!(
            page("org/repo", &config)
                .to_string()
                .contains("main, release/1")
        );
    }
}
