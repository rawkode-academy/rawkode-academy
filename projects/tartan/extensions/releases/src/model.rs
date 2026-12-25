//! A release and what may happen to it.

use semver::Version;
use serde::{Deserialize, Serialize};
use tartan_ext::serde_json::Value;
use tartan_ext::{Actor, Error, context};

/// A publication that has not been answered for this long may be asked for again.
const PUBLISH_STALE_MS: u64 = 60 * 60 * 1000;
/// The largest notes, so that they fit in the tag's message.
const NOTES_MAX: usize = 60_000;
const ASSETS_MAX: usize = 100;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Author {
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl Author {
    pub fn of(actor: Option<&Actor>) -> Result<Self, Error> {
        let (account, agent) = context::attribution(actor)?;
        Ok(Self {
            account: account.into(),
            agent: agent.map(String::from),
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Draft,
    /// The host has been asked for the tag and has not answered.
    Publishing,
    Published,
    /// Published, and no longer to be used.
    Withdrawn,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Publishing => "publishing",
            Self::Published => "published",
            Self::Withdrawn => "withdrawn",
        }
    }
}

/// Where the installation is and how it names tags.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    /// The project's name and root directory, for an installation on a project.
    pub project: Option<(String, String)>,
    tag: String,
    pub branch: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Settings {
    tag: Option<String>,
    branch: Option<String>,
}

impl Place {
    /// From the installation's settings (`cue/releases.cue`) and `host.installation`.
    pub fn new(config: Value, installation: &Value) -> Self {
        let settings: Settings = tartan_ext::serde_json::from_value(config).unwrap_or_default();
        let text = |key: &str| {
            installation["project"][key]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        };
        let project = Some((text("name"), text("root"))).filter(|(name, _)| !name.is_empty());
        let usual = match project {
            Some(_) => "{project}/v{version}",
            None => "v{version}",
        };
        let tag = settings
            .tag
            .filter(|tag| tag.contains("{version}"))
            .unwrap_or_else(|| usual.into());
        Self {
            tag: match &project {
                Some((name, _)) => tag.replace("{project}", name),
                None => tag,
            },
            project,
            branch: settings.branch.unwrap_or_else(|| "main".into()),
        }
    }

    /// The directory whose commits count, when it is not the whole repository.
    pub fn path(&self) -> Option<&str> {
        self.project
            .as_ref()
            .map(|(_, root)| root.trim_matches('/'))
            .filter(|root| !root.is_empty() && *root != ".")
    }

    /// The short name of `version`'s tag.
    pub fn tag(&self, version: &Version) -> String {
        self.tag.replacen("{version}", &version.to_string(), 1)
    }

    /// A tag as an example.
    pub fn example(&self) -> String {
        self.tag(&Version::new(1, 2, 0))
    }

    /// The version a short tag name stands for, if it is one of this place's.
    pub fn version(&self, tag: &str) -> Option<Version> {
        let (before, after) = self.tag.split_once("{version}")?;
        let version = tag.strip_prefix(before)?.strip_suffix(after)?;
        parse_version(version).ok()
    }

    /// The first line of a tag's message.
    pub fn title(&self, version: &Version) -> String {
        match &self.project {
            Some((name, _)) => format!("{name} {version}"),
            None => version.to_string(),
        }
    }
}

pub fn parse_version(text: &str) -> Result<Version, Error> {
    let version = Version::parse(text.trim()).map_err(|_| {
        Error::invalid(format!(
            "{text:?} is not a version such as 1.2.0 or 1.2.0-rc.1"
        ))
    })?;
    if !version.build.is_empty() {
        return Err(Error::invalid("a version cannot have build metadata (+…)"));
    }
    if version.pre.len() > 64 {
        return Err(Error::invalid("the pre-release part is too long"));
    }
    Ok(version)
}

/// Text that sorts as versions do: numbers are padded, a pre-release comes before its release,
/// and each of its identifiers ends in a byte below any that an identifier may have.
pub fn sort_key(version: &Version) -> String {
    let mut key = format!(
        "{:020}.{:020}.{:020}",
        version.major, version.minor, version.patch
    );
    if version.pre.is_empty() {
        key.push('~');
        return key;
    }
    for part in version.pre.split('.') {
        match part.parse::<u64>() {
            Ok(number) => key.push_str(&format!("0{number:020}!")),
            // A number too long to parse still sorts among numbers, by length first.
            Err(_) if part.bytes().all(|b| b.is_ascii_digit()) => {
                key.push_str(&format!("0:{:02}{part}!", part.len()));
            }
            Err(_) => key.push_str(&format!("1{part}!")),
        }
    }
    key
}

/// A file that belongs to a release, kept elsewhere.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    /// Existing snapshots and form submissions describe files.
    #[serde(default)]
    pub kind: tartan_release_statement::Kind,
    pub name: String,
    pub url: String,
    /// `sha256:` and 64 hexadecimal digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

impl Asset {
    fn check(mut self) -> Result<Self, Error> {
        self.name = self.name.trim().into();
        self.url = self.url.trim().into();
        self.digest = self
            .digest
            .map(|d| d.trim().to_ascii_lowercase())
            .filter(|d| !d.is_empty());
        if self.name.is_empty() || self.name.len() > 200 || self.name.chars().any(char::is_control)
        {
            return Err(Error::invalid(
                "a file's name must be one line of 1 to 200 bytes",
            ));
        }
        if !self.url.starts_with("https://")
            || self.url.len() > 2000
            || self
                .url
                .chars()
                .any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(Error::invalid("a file's address must be an https:// URL"));
        }
        if self.kind == tartan_release_statement::Kind::Image && self.digest.is_none() {
            return Err(Error::invalid("an image needs its manifest digest"));
        }
        if let Some(digest) = &self.digest
            && !digest
                .strip_prefix("sha256:")
                .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Error::invalid(
                "a digest is sha256: and 64 hexadecimal digits",
            ));
        }
        Ok(self)
    }
}

/// Why the last attempt to publish it failed.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Problem {
    /// The host's code: `tag_exists`, `refused`, …
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub prerelease: bool,
    pub state: State,
    /// The tag's short name. It exists once the release is published.
    pub tag: String,
    pub commit: String,
    /// The branch a draft follows when it is updated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The version its notes start after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    pub notes: String,
    /// Whether a person wrote the notes, so that they are never written over.
    #[serde(default)]
    pub notes_edited: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
    /// The original statement and verified identities. Absent in older releases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approvals: Option<crate::signatures::Approvals>,
    pub created_ms: u64,
    pub updated_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_ms: Option<u64>,
    /// Who drafted it. None when it began as a pushed tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<Author>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_by: Option<Author>,
    /// The host's job while publishing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// Why it was withdrawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<String>,
}

pub fn check_notes(notes: &str) -> Result<String, Error> {
    if notes.len() > NOTES_MAX || notes.contains('\0') {
        return Err(Error::invalid(format!(
            "notes must be at most {NOTES_MAX} bytes"
        )));
    }
    Ok(notes.trim().into())
}

impl Release {
    fn refuse(&self, what: &str) -> Error {
        Error::conflict(format!(
            "{} is {} and cannot be {what}",
            self.version,
            self.state.as_str()
        ))
    }

    /// Whether it has a tag.
    pub fn is_out(&self) -> bool {
        matches!(self.state, State::Published | State::Withdrawn)
    }

    /// Whether publishing it may be asked for now.
    pub fn publishable(&self, now: u64) -> Result<(), Error> {
        match self.state {
            State::Draft => Ok(()),
            State::Publishing if now.saturating_sub(self.updated_ms) > PUBLISH_STALE_MS => Ok(()),
            _ => Err(self.refuse("published")),
        }
    }

    /// Whether it is still a draft, for what only a draft allows.
    pub fn drafted(&self, what: &str) -> Result<(), Error> {
        match self.state {
            State::Draft => Ok(()),
            _ => Err(self.refuse(what)),
        }
    }

    pub fn withdraw(&mut self, reason: &str) -> Result<(), Error> {
        if self.state != State::Published {
            return Err(self.refuse("withdrawn"));
        }
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > 2000 {
            return Err(Error::invalid("a reason must be 1 to 2000 bytes"));
        }
        self.state = State::Withdrawn;
        self.withdrawn = Some(reason.into());
        Ok(())
    }

    pub fn restore(&mut self) -> Result<(), Error> {
        if self.state != State::Withdrawn {
            return Err(self.refuse("restored"));
        }
        self.state = State::Published;
        self.withdrawn = None;
        Ok(())
    }

    pub fn editable_assets(&self) -> bool {
        self.state == State::Draft || (self.is_out() && self.approvals.is_none())
    }

    /// Adds a file, or replaces the one with its name.
    pub fn attach(&mut self, asset: Asset) -> Result<(), Error> {
        if !self.editable_assets() {
            return Err(self.refuse("changed after signing or during publication"));
        }
        let asset = asset.check()?;
        match self.assets.iter().position(|a| a.name == asset.name) {
            Some(at) => self.assets[at] = asset,
            None if self.assets.len() >= ASSETS_MAX => {
                return Err(Error::invalid(format!(
                    "a release has at most {ASSETS_MAX} files"
                )));
            }
            None => self.assets.push(asset),
        }
        self.assets.sort_by(|a, b| a.name.cmp(&b.name));
        self.approvals = None;
        Ok(())
    }

    pub fn detach(&mut self, name: &str) -> Result<(), Error> {
        if !self.editable_assets() {
            return Err(self.refuse("changed after signing or during publication"));
        }
        let before = self.assets.len();
        self.assets.retain(|asset| asset.name != name);
        if self.assets.len() == before {
            return Err(Error::not_found(format!("file {name}")));
        }
        self.approvals = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_ext::serde_json::json;

    fn place(config: Value, project: Value) -> Place {
        Place::new(
            config,
            &json!({"repositoryPath": "acme", "project": project}),
        )
    }

    fn version(text: &str) -> Version {
        parse_version(text).expect("a version")
    }

    #[test]
    fn tags_name_the_project_and_the_version() {
        let repo = place(json!({}), Value::Null);
        assert_eq!(repo.tag(&version("1.2.0")), "v1.2.0");
        assert_eq!(repo.version("v1.2.0-rc.1"), Some(version("1.2.0-rc.1")));
        for other in ["1.2.0", "web/v1.2.0", "v1.2", "vnext"] {
            assert_eq!(repo.version(other), None, "{other}");
        }
        assert_eq!(repo.path(), None);

        let web = json!({"name": "web", "root": "projects/web"});
        let project = place(json!({}), web.clone());
        assert_eq!(project.tag(&version("1.2.0")), "web/v1.2.0");
        assert_eq!(project.version("web/v1.2.0"), Some(version("1.2.0")));
        assert_eq!(project.version("api/v1.2.0"), None);
        assert_eq!(project.path(), Some("projects/web"));
        assert_eq!(project.title(&version("1.2.0")), "web 1.2.0");

        let bare = place(json!({"tag": "{version}", "branch": "trunk"}), Value::Null);
        assert_eq!(bare.version("0.27.1"), Some(version("0.27.1")));
        assert_eq!(bare.branch, "trunk");
        let suffixed = place(json!({"tag": "{project}-{version}-final"}), web);
        assert_eq!(suffixed.version("web-1.0.0-final"), Some(version("1.0.0")));
    }

    #[test]
    fn keys_sort_as_versions_do() {
        let order = [
            "0.9.10",
            "1.0.0-1",
            "1.0.0-2",
            "1.0.0-10",
            "1.0.0-99999999999999999999999",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-alpha-1",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0-rc.1",
            "1.0.0",
            "1.0.1",
            "1.10.0",
            "10.0.0",
        ];
        for pair in order.windows(2) {
            let (a, b) = (version(pair[0]), version(pair[1]));
            assert!(a < b, "{a} {b}");
            assert!(sort_key(&a) < sort_key(&b), "{a} {b}");
        }
        assert!(parse_version("1.0.0+build").is_err());
    }

    fn release(state: State) -> Release {
        Release {
            version: "1.0.0".into(),
            prerelease: false,
            state,
            tag: "v1.0.0".into(),
            commit: "a".repeat(40),
            branch: None,
            previous: None,
            notes: String::new(),
            notes_edited: false,
            assets: vec![],
            approvals: None,
            created_ms: 0,
            updated_ms: 0,
            published_ms: None,
            author: None,
            published_by: None,
            job: None,
            problem: None,
            withdrawn: None,
        }
    }

    #[test]
    fn states_change_only_where_they_may() {
        assert!(release(State::Draft).publishable(0).is_ok());
        assert!(release(State::Publishing).publishable(1).is_err());
        assert!(
            release(State::Publishing)
                .publishable(PUBLISH_STALE_MS + 1)
                .is_ok()
        );
        assert!(release(State::Published).publishable(u64::MAX).is_err());
        assert!(release(State::Draft).withdraw("broken").is_err());
        let mut published = release(State::Published);
        assert!(published.withdraw(" ").is_err());
        published.withdraw("broken").expect("withdrawn");
        assert!(published.is_out());
        published.restore().expect("restored");
        assert_eq!(published, release(State::Published));
        assert!(published.restore().is_err());
    }

    #[test]
    fn files_are_checked_and_replaced_by_name() {
        let mut release = release(State::Published);
        let asset = |name: &str, url: &str, digest: Option<&str>| Asset {
            kind: tartan_release_statement::Kind::File,
            name: name.into(),
            url: url.into(),
            digest: digest.map(str::to_owned),
        };
        for bad in [
            asset("", "https://a.example/x", None),
            asset("x", "http://a.example/x", None),
            asset("x", "https://a.example/x y", None),
            asset("x", "https://a.example/x", Some("md5:1")),
        ] {
            assert!(release.attach(bad).is_err());
        }
        let digest = format!("sha256:{}", "A".repeat(64));
        release
            .attach(asset("b", "https://a.example/b", Some(&digest)))
            .expect("added");
        release
            .attach(asset("a", "https://a.example/a", Some("")))
            .expect("added");
        release
            .attach(asset("b", "https://a.example/c", None))
            .expect("replaced");
        let names: Vec<_> = release
            .assets
            .iter()
            .map(|a| (a.name.as_str(), a.url.as_str()))
            .collect();
        assert_eq!(
            names,
            [("a", "https://a.example/a"), ("b", "https://a.example/c")]
        );
        assert!(release.detach("c").is_err());
        release.detach("a").expect("removed");
    }
}
