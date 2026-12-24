//! Which files on the default branch only change with an approval (`cue/reviews.cue`).

use serde::Deserialize;
use tartan_ext::serde_json::{self, Value};
use tartan_ext::{Error, git, host};

/// The branch the rules are about: the one whose configuration the forge applies.
pub const DEFAULT_BRANCH: &str = "main";
/// The most files a review names as covered.
const NAMED: usize = 20;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    approvals: Vec<Rule>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    paths: Vec<String>,
    #[serde(default)]
    except: Vec<String>,
}

impl Rule {
    fn covers(&self, path: &str) -> bool {
        self.paths.iter().any(|glob| matches(glob, path))
            && !self.except.iter().any(|glob| matches(glob, path))
    }
}

/// What a change needs an approval for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Covered {
    /// The first of the files.
    pub paths: Vec<String>,
    /// How many files there are.
    pub count: usize,
    /// Why everything counts, when that is so.
    pub reason: Option<&'static str>,
}

impl Covered {
    fn everything(reason: &'static str) -> Self {
        Self {
            reason: Some(reason),
            ..Self::default()
        }
    }

    /// Whether an approval is needed at all.
    pub fn any(&self) -> bool {
        self.count > 0 || self.reason.is_some()
    }

    /// `5 files in docs/plans` where they are in one directory, or [`Self::text`].
    pub fn short(&self) -> String {
        let Some((first, rest)) = self.paths.split_first() else {
            return self.text();
        };
        let mut shared: Vec<&str> = first.split('/').collect();
        shared.pop();
        for path in rest {
            let same = shared
                .iter()
                .zip(path.split('/'))
                .take_while(|(a, b)| *a == b);
            shared.truncate(same.count());
        }
        // Where there are more than are named, the others may be elsewhere.
        if rest.is_empty() || shared.is_empty() || self.count > self.paths.len() {
            return self.text();
        }
        format!("{} files in {}", self.count, shared.join("/"))
    }

    /// `a.md, b.md and 3 more files`, or why everything counts.
    pub fn text(&self) -> String {
        if let Some(reason) = self.reason {
            return reason.to_owned();
        }
        let shown: Vec<&str> = self.paths.iter().take(3).map(String::as_str).collect();
        match self.count - shown.len() {
            0 => shown.join(", "),
            1 => format!("{} and 1 more file", shown.join(", ")),
            more => format!("{} and {more} more files", shown.join(", ")),
        }
    }
}

/// The installation's rules. `None` when its settings make no sense: another file of the
/// configuration may have added something this version doesn't know. Everything needs an
/// approval then, which still lets the repair in.
pub struct Rules(Option<Vec<Rule>>);

impl Rules {
    pub fn read() -> Self {
        Self::of(host::config())
    }

    fn of(config: Value) -> Self {
        if config.is_null() {
            return Self(Some(Vec::new()));
        }
        let settings = serde_json::from_value::<Settings>(config).ok();
        Self(settings.map(|settings| settings.approvals))
    }

    /// Whether nothing needs an approval.
    pub fn is_empty(&self) -> bool {
        self.0.as_ref().is_some_and(Vec::is_empty)
    }

    fn covered(&self, paths: &[String], truncated: bool) -> Covered {
        let Some(rules) = &self.0 else {
            return Covered::everything(
                "the settings of Reviews can't be read, so every change needs one",
            );
        };
        if rules.is_empty() {
            return Covered::default();
        }
        if truncated {
            return Covered::everything("it changes too many files to list");
        }
        let covered: Vec<&String> = paths
            .iter()
            .filter(|path| rules.iter().any(|rule| rule.covers(path)))
            .collect();
        Covered {
            count: covered.len(),
            paths: covered.into_iter().take(NAMED).cloned().collect(),
            reason: None,
        }
    }

    /// What landing `head` on the default branch needs an approval for, when that is at `base`.
    /// Fails with `not-found` for commits that aren't here.
    pub fn change(&self, base: &str, head: &str) -> Result<Covered, Error> {
        if self.is_empty() {
            return Ok(Covered::default());
        }
        let changed = git::changed_paths(base, head)?;
        Ok(self.covered(&changed.paths, changed.truncated))
    }

    /// The same for a push that puts the branch at `new`. One that rewinds it also takes out
    /// what `old` had.
    pub fn push(&self, old: &str, new: &str) -> Result<Covered, Error> {
        if self.is_empty() {
            return Ok(Covered::default());
        }
        let brought = git::changed_paths(old, new)?;
        let undone = git::changed_paths(new, old)?;
        let mut paths = brought.paths;
        if !git::is_ancestor(old, new)? {
            paths.extend(undone.paths);
        }
        paths.sort_unstable();
        paths.dedup();
        Ok(self.covered(&paths, brought.truncated || undone.truncated))
    }
}

/// Whether `path` matches `glob`: `**` is any number of directories, `*` anything within one
/// name and `?` one character of it.
fn matches(glob: &str, path: &str) -> bool {
    fn parts(glob: &[&str], path: &[&str]) -> bool {
        match glob.split_first() {
            None => path.is_empty(),
            Some((&"**", rest)) => (0..=path.len()).any(|skip| {
                // At the end it stands for what is inside, not for the directory itself.
                (!rest.is_empty() || skip > 0) && parts(rest, &path[skip..])
            }),
            Some((name, rest)) => path.split_first().is_some_and(|(first, others)| {
                let (name, first): (Vec<char>, Vec<char>) =
                    (name.chars().collect(), first.chars().collect());
                within(&name, &first) && parts(rest, others)
            }),
        }
    }
    fn within(glob: &[char], name: &[char]) -> bool {
        match glob.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => (0..=name.len()).any(|skip| within(rest, &name[skip..])),
            Some((wanted, rest)) => name.split_first().is_some_and(|(found, others)| {
                (*wanted == '?' || wanted == found) && within(rest, others)
            }),
        }
    }
    let (glob, path): (Vec<&str>, Vec<&str>) =
        (glob.split('/').collect(), path.split('/').collect());
    parts(&glob, &path)
}

#[cfg(test)]
mod tests {
    use tartan_ext::serde_json::json;

    use super::*;

    fn rules() -> Rules {
        Rules::of(json!({"approvals": [{
            "paths": ["**/openspec/changes/**", "approvals.cue"],
            "except": ["**/openspec/changes/*/tasks.md", "**/openspec/changes/archive/**"],
        }]}))
    }

    fn covered(paths: &[&str]) -> Covered {
        let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
        rules().covered(&paths, false)
    }

    #[test]
    fn a_rule_covers_its_paths_except_the_exceptions() {
        for path in [
            "openspec/changes/private-issues/proposal.md",
            "projects/tartan/openspec/changes/private-issues/specs/issues/spec.md",
            "approvals.cue",
        ] {
            assert!(covered(&[path]).any(), "{path}");
        }
        for path in [
            "projects/tartan/openspec/changes/private-issues/tasks.md",
            "projects/tartan/openspec/changes/archive/2026-12-24-private-issues/proposal.md",
            "projects/tartan/openspec/specs/issues/spec.md",
            "projects/tartan/openspec/changes",
            "projects/approvals.cue",
            "src/main.rs",
        ] {
            assert!(!covered(&[path]).any(), "{path}");
        }
        let folder = "openspec/changes/a";
        let two = covered(&[
            "openspec/changes/a/b.md",
            "openspec/changes/a/specs/c/spec.md",
        ]);
        assert_eq!(two.short(), format!("2 files in {folder}"));
        let one = covered(&["openspec/changes/a/b.md"]);
        assert_eq!(one.short(), format!("{folder}/b.md"));
        let apart = covered(&["approvals.cue", "openspec/changes/a/b.md"]);
        assert_eq!(apart.short(), format!("approvals.cue, {folder}/b.md"));

        let many: Vec<String> = (0..25)
            .map(|n| format!("openspec/changes/a/{n:02}.md"))
            .collect();
        let found = rules().covered(&many, false);
        assert_eq!((found.count, found.paths.len()), (25, NAMED));
        assert_eq!(
            found.text(),
            "openspec/changes/a/00.md, openspec/changes/a/01.md, openspec/changes/a/02.md and 22 more files"
        );
    }

    #[test]
    fn what_cannot_be_known_needs_an_approval() {
        assert!(rules().covered(&[], true).any(), "a list cut short");
        for config in [
            json!({"approvals": [], "off": true}),
            json!({"approvals": [{"paths": ["a"], "only": "b"}]}),
            json!({"approvals": [{"except": ["**"]}]}),
            json!({"approvals": "none"}),
        ] {
            let rules = Rules::of(config.clone());
            assert!(!rules.is_empty(), "{config}");
            assert!(rules.covered(&["a".into()], false).any(), "{config}");
        }
        for config in [Value::Null, json!({}), json!({"approvals": []})] {
            let rules = Rules::of(config);
            assert!(rules.is_empty());
            assert!(!rules.covered(&["a".into()], true).any());
        }
    }
}
