//! The configuration an import commits when the source has none: a CUE module depending on
//! the forge's Issues and types modules, and a `tartan.cue` that installs Issues with a
//! `labels` property holding the source's labels. It is the same configuration a person would
//! write (see the web's onboarding), so the repository stays configured as code.

/// The CUE language version the files declare.
const LANGUAGE_VERSION: &str = "v0.14.1";
/// The most options a select property takes (`tartan.rawkode.academy/types`' `#Options`).
pub(crate) const LABELS_MAX: usize = 100;
/// The longest option.
const OPTION_MAX_CHARS: usize = 100;

/// The Issues and types module versions the forge serves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ModuleVersions {
    pub types: String,
    pub issues: String,
}

/// The labels that become the `labels` property's options: distinct, non-empty, at most
/// [`OPTION_MAX_CHARS`] each, and at most [`LABELS_MAX`] of them, in the source's order.
pub(crate) fn label_options(labels: &[String]) -> Vec<String> {
    let mut options: Vec<String> = Vec::new();
    for label in labels {
        let fits = !label.is_empty() && label.chars().count() <= OPTION_MAX_CHARS;
        if fits && !options.contains(label) {
            options.push(label.clone());
        }
        if options.len() == LABELS_MAX {
            break;
        }
    }
    options
}

/// `cue.mod/module.cue` for the repository at `path`.
pub(crate) fn module_cue(path: &str, versions: &ModuleVersions) -> String {
    format!(
        "module: \"tartan.example/{path}\"
language: version: \"{LANGUAGE_VERSION}\"
deps: {{
\t\"tartan.rawkode.academy/types@v0\": v:  \"{types}\"
\t\"tartan.rawkode.academy/issues@v0\": v: \"{issues}\"
}}
",
        types = versions.types,
        issues = versions.issues,
    )
}

/// `tartan.cue`, installing Issues; `options` become the `labels` property, which is left out
/// when there are none.
pub(crate) fn tartan_cue(source: &str, options: &[String]) -> String {
    if options.is_empty() {
        return format!(
            "package tartan

import \"tartan.rawkode.academy/issues\"

// Issues, holding the issues imported from {source}.
extensions: \"issues.tartan.rawkode.academy\": issues.#Extension & {{
\tsettings: properties: {{}}
}}
"
        );
    }
    let quoted: Vec<String> = options
        .iter()
        .map(|option| {
            // A JSON string is a CUE string, except that CUE reads `\(` as interpolation; JSON
            // writes a backslash as `\\`, so none can appear.
            serde_json::to_string(option).expect("a string encodes")
        })
        .collect();
    let options = quoted
        .iter()
        .map(|option| format!("\t\t\t\t{option},\n"))
        .collect::<String>();
    format!(
        "package tartan

import (
\t\"tartan.rawkode.academy/types\"
\t\"tartan.rawkode.academy/issues\"
)

// Issues, holding the issues imported from {source}, with its labels.
extensions: \"issues.tartan.rawkode.academy\": issues.#Extension & {{
\tsettings: properties: {{
\t\tlabels: types.#MultiSelect & {{
\t\t\tlabel: \"Labels\"
\t\t\toptions: [
{options}\t\t\t]
\t\t}}
\t}}
}}
"
    )
}

/// `tartan.cue` for a repository that is already a CUE module: the same installation as
/// [`tartan_cue`], spelled out as the values `issues.#Extension` and `types.#MultiSelect` give,
/// so it imports nothing and the repository's `cue.mod/module.cue` is left as it is.
/// `issues_version` is the Issues module's tag (`v0.10.0`); the extension version drops the `v`.
pub(crate) fn standalone_tartan_cue(
    source: &str,
    issues_version: &str,
    options: &[String],
) -> String {
    let version = issues_version.strip_prefix('v').unwrap_or(issues_version);
    let properties = if options.is_empty() {
        "{}".to_owned()
    } else {
        let options = options
            .iter()
            .map(|option| {
                format!(
                    "\t\t\t\t{},\n",
                    serde_json::to_string(option).expect("a string encodes")
                )
            })
            .collect::<String>();
        format!(
            "{{
\t\tlabels: {{
\t\t\tname:  \"labels\"
\t\t\tkind:  \"multiselect\"
\t\t\tlabel: \"Labels\"
\t\t\toptions: [
{options}\t\t\t]
\t\t}}
\t}}"
        )
    };
    format!(
        "package tartan

// Issues, holding the issues imported from {source}. The repository was already a CUE module,
// so this spells the installation out rather than importing tartan.rawkode.academy/issues;
// add that module to cue.mod/module.cue to have CUE check it.
extensions: \"issues.tartan.rawkode.academy\": {{
\tid:      \"issues.tartan.rawkode.academy\"
\tversion: \"{version}\"
\tsettings: properties: {properties}
}}
"
    )
}

/// The highest semantic version among `tags` (`v0.10.0` over `v0.9.0`).
pub(crate) fn highest(tags: &[String]) -> Option<String> {
    let parse = |tag: &str| -> Option<(u64, u64, u64)> {
        let core = tag.strip_prefix('v')?.split(['-', '+']).next()?;
        let mut parts = core.split('.').map(str::parse::<u64>);
        Some((
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        ))
    };
    tags.iter()
        .filter_map(|tag| parse(tag).map(|version| (version, tag)))
        .max_by_key(|(version, _)| *version)
        .map(|(_, tag)| tag.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_become_distinct_options() {
        let labels: Vec<String> = ["bug", "bug", "", "good first issue"]
            .iter()
            .map(|l| (*l).to_owned())
            .chain(std::iter::once("x".repeat(101)))
            .collect();
        assert_eq!(label_options(&labels), vec!["bug", "good first issue"]);
        let many: Vec<String> = (0..150).map(|n| format!("l{n}")).collect();
        assert_eq!(label_options(&many).len(), LABELS_MAX);
    }

    #[test]
    fn the_configuration_installs_issues() {
        let versions = ModuleVersions {
            types: "v0.2.0".into(),
            issues: "v0.10.0".into(),
        };
        let module = module_cue("acme/api", &versions);
        assert!(module.contains("module: \"tartan.example/acme/api\""));
        assert!(module.contains("\"tartan.rawkode.academy/issues@v0\": v: \"v0.10.0\""));

        let plain = tartan_cue("github.com/acme/api", &[]);
        assert!(!plain.contains("types"), "an unused import is a CUE error");
        assert!(plain.contains("issues.#Extension"));

        let labelled = tartan_cue(
            "github.com/acme/api",
            &["bug".into(), "say \"hi\" \\(x)".into()],
        );
        assert!(labelled.contains("types.#MultiSelect"));
        assert!(labelled.contains("\"bug\","));
        assert!(labelled.contains(r#""say \"hi\" \\(x)","#));
    }

    #[tokio::test]
    async fn a_cue_module_gets_a_tartan_cue_that_imports_nothing() {
        let labelled = standalone_tartan_cue(
            "github.com/acme/mono",
            "v0.10.0",
            &["bug".into(), "say \"hi\" \\(x)".into()],
        );
        assert!(!labelled.contains("\nimport"), "{labelled}");
        // A cuenv monorepo: a CUE v0.18 module whose root also holds `package cuenv`.
        let files = tartan_config::ConfigFiles::from_iter([
            (
                "cue.mod/module.cue".to_owned(),
                "module: \"github.com/acme/mono\"\nlanguage: version: \"v0.18.0\"\n".to_owned(),
            ),
            ("env.cue".to_owned(), "package cuenv\n".to_owned()),
            ("tartan.cue".to_owned(), labelled),
        ]);
        let config = tartan_config::evaluate(files).await.expect("evaluates");
        let issues = &config.extensions["issues.tartan.rawkode.academy"];
        assert_eq!(issues.version, "0.10.0");
        assert_eq!(
            issues.settings["properties"]["labels"],
            serde_json::json!({
                "name": "labels",
                "kind": "multiselect",
                "label": "Labels",
                "options": ["bug", "say \"hi\" \\(x)"],
            })
        );

        let plain = standalone_tartan_cue("github.com/acme/mono", "v0.10.0", &[]);
        let files = tartan_config::ConfigFiles::from_iter([
            (
                "cue.mod/module.cue".to_owned(),
                "module: \"github.com/acme/mono\"\nlanguage: version: \"v0.18.0\"\n".to_owned(),
            ),
            ("tartan.cue".to_owned(), plain),
        ]);
        let config = tartan_config::evaluate(files).await.expect("evaluates");
        assert_eq!(
            config.extensions["issues.tartan.rawkode.academy"].settings,
            serde_json::json!({"properties": {}})
        );
    }

    #[test]
    fn the_highest_version_wins() {
        let tags: Vec<String> = ["v0.9.0", "v0.10.0", "v0.2.1", "latest"]
            .iter()
            .map(|t| (*t).to_owned())
            .collect();
        assert_eq!(highest(&tags).as_deref(), Some("v0.10.0"));
        assert_eq!(highest(&[]), None);
    }
}
