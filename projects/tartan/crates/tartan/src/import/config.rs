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
