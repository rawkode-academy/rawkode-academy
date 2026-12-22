//! Release notes and the next version, from commit messages in the Conventional Commits form
//! (`feat(web): add search`). Commits written another way are listed under "Other changes".

use semver::Version;

/// Types that change nothing for the people who use what is released.
const INTERNAL: [&str; 8] = [
    "build", "chore", "ci", "docs", "refactor", "release", "style", "test",
];
/// Lines the notes list before they are cut.
const MAX_LINES: usize = 200;

/// The parts of a commit that notes use.
pub struct Change<'a> {
    pub id: &'a str,
    pub message: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
struct Subject<'a> {
    kind: Option<&'a str>,
    scope: Option<&'a str>,
    breaking: bool,
    text: &'a str,
}

fn subject(message: &str) -> Subject<'_> {
    let line = message.lines().next().unwrap_or_default().trim();
    let footer = message
        .lines()
        .any(|l| l.starts_with("BREAKING CHANGE:") || l.starts_with("BREAKING-CHANGE:"));
    let plain = Subject {
        kind: None,
        scope: None,
        breaking: footer,
        text: line,
    };
    let Some((head, text)) = line.split_once(':') else {
        return plain;
    };
    let (head, bang) = match head.strip_suffix('!') {
        Some(head) => (head, true),
        None => (head, false),
    };
    let (kind, scope) = match head.split_once('(') {
        Some((kind, rest)) => match rest.strip_suffix(')') {
            Some(scope) => (kind, Some(scope)),
            None => return plain,
        },
        None => (head, None),
    };
    if kind.is_empty() || !kind.bytes().all(|b| b.is_ascii_lowercase()) || text.trim().is_empty() {
        return plain;
    }
    Subject {
        kind: Some(kind),
        scope,
        breaking: footer || bang,
        text: text.trim(),
    }
}

/// Markdown notes for `changes`, newest first. `more` says that there are older ones.
pub fn write(changes: &[Change<'_>], more: bool) -> String {
    let titles = [
        "Breaking changes",
        "Features",
        "Fixes",
        "Performance",
        "Other changes",
    ];
    let mut sections: [Vec<String>; 5] = Default::default();
    let mut lines = 0;
    let mut cut = more;
    for change in changes {
        let subject = subject(change.message);
        let section = match subject.kind {
            _ if subject.breaking => 0,
            Some("feat") => 1,
            Some("fix") => 2,
            Some("perf") => 3,
            Some(kind) if INTERNAL.contains(&kind) => continue,
            None if subject.text.starts_with("Merge ") => continue,
            _ => 4,
        };
        if lines == MAX_LINES {
            cut = true;
            break;
        }
        lines += 1;
        let scope = subject
            .scope
            .map(|scope| format!("**{scope}:** "))
            .unwrap_or_default();
        let id = change.id.get(..10).unwrap_or(change.id);
        sections[section].push(format!("- {scope}{} (`{id}`)", subject.text));
    }
    let mut notes: Vec<String> = titles
        .iter()
        .zip(sections)
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(title, lines)| format!("## {title}\n\n{}", lines.join("\n")))
        .collect();
    if notes.is_empty() {
        notes.push("Internal changes only.".into());
    }
    if cut {
        notes.push("Older changes are not listed.".into());
    }
    notes.join("\n\n")
}

/// The version after `last` that `changes` ask for. Before 1.0.0 a breaking change raises the
/// minor version.
pub fn next(last: &Version, changes: &[Change<'_>]) -> Version {
    let mut level = 0;
    for change in changes {
        let subject = subject(change.message);
        level = level.max(match subject.kind {
            _ if subject.breaking => 2,
            Some("feat") => 1,
            _ => 0,
        });
    }
    match level {
        2 if last.major > 0 => Version::new(last.major + 1, 0, 0),
        1 | 2 => Version::new(last.major, last.minor + 1, 0),
        _ => Version::new(last.major, last.minor, last.patch + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes<'a>(messages: &[&'a str]) -> Vec<Change<'a>> {
        messages
            .iter()
            .map(|message| Change {
                id: "0123456789abcdef",
                message,
            })
            .collect()
    }

    #[test]
    fn subjects_are_read_or_kept_whole() {
        let read = subject("feat(web)!: add: search\n\nbody");
        assert_eq!(read.kind, Some("feat"));
        assert_eq!(read.scope, Some("web"));
        assert!(read.breaking);
        assert_eq!(read.text, "add: search");
        assert!(subject("fix: a\n\nBREAKING CHANGE: b").breaking);
        for whole in ["Add search", "Note: this", "feat(web: x", "feat:"] {
            assert_eq!(subject(whole).kind, None, "{whole}");
            assert_eq!(subject(whole).text, whole);
        }
    }

    #[test]
    fn notes_group_what_users_notice() {
        let notes = write(
            &changes(&[
                "fix(web): b",
                "feat: a",
                "chore: c",
                "Say hello",
                "Merge branch 'x'",
                "feat!: d",
            ]),
            false,
        );
        assert_eq!(
            notes,
            "## Breaking changes\n\n- d (`0123456789`)\n\n## Features\n\n- a (`0123456789`)\n\n\
             ## Fixes\n\n- **web:** b (`0123456789`)\n\n## Other changes\n\n- Say hello (`0123456789`)"
        );
        assert_eq!(write(&changes(&["ci: x"]), false), "Internal changes only.");
        let long = write(&changes(&vec!["fix: x"; MAX_LINES + 1]), false);
        assert!(long.ends_with("Older changes are not listed."));
    }

    #[test]
    fn the_next_version_follows_the_changes() {
        for (last, messages, expected) in [
            ("1.2.3", vec!["fix: a"], "1.2.4"),
            ("1.2.3", vec!["fix: a", "feat: b"], "1.3.0"),
            ("1.2.3", vec!["feat!: a", "feat: b"], "2.0.0"),
            ("0.2.3", vec!["feat!: a"], "0.3.0"),
            ("0.2.3", vec!["whatever"], "0.2.4"),
        ] {
            let last = Version::parse(last).expect("version");
            assert_eq!(next(&last, &changes(&messages)).to_string(), expected);
        }
    }
}
