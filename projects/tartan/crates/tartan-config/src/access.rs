//! The `access` field: who else may do what in this repository.
//!
//! ```cue
//! access: {
//!     roles: contributor: permissions: ["branches.push", "pulls.open"]
//!     groups: friends: {members: ["alice"], roles: ["contributor"]}
//!     users: alice: identity: "example:sub:1029"
//! }
//! ```
//!
//! No role is built in. A person has every permission of their roles, of their groups and of
//! their own; nothing takes one away. The forge's owners are in the deployment's configuration
//! and may do everything without being named here.
//!
//! A permission is `<area>.<name>`. The areas of [`CORE`] are the forge's own; any other area is
//! an extension's, by the first label of its id (`pulls` for `pulls.tartan.rawkode.academy`), and
//! which permissions it has is in its manifest. `<area>.*` is all of an area and `*` is
//! everything in the repository.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::ConfigError;
use crate::identity_ref::IdentityRef;

/// See the repository. Implied by every other permission.
pub const REPOSITORY_READ: &str = "repository.read";
/// Create, push and delete branches other than the default one.
pub const BRANCHES_PUSH: &str = "branches.push";
/// Create, move and delete tags.
pub const TAGS_PUSH: &str = "tags.push";
/// Push container images.
pub const IMAGES_PUSH: &str = "images.push";
/// See CI runs and their logs.
pub const BUILDS_READ: &str = "builds.read";
/// Start, stop and repeat CI runs.
pub const BUILDS_RUN: &str = "builds.run";
/// Have CI trust what one pushes: its runs get the repository's logins and secrets.
pub const BUILDS_TRUSTED: &str = "builds.trusted";
/// Land changes to `access` itself.
pub const ACCESS_CHANGE: &str = "access.change";

/// The forge's own permissions.
pub const CORE: [&str; 8] = [
    REPOSITORY_READ,
    BRANCHES_PUSH,
    TAGS_PUSH,
    IMAGES_PUSH,
    BUILDS_READ,
    BUILDS_RUN,
    BUILDS_TRUSTED,
    ACCESS_CHANGE,
];

const EVERYTHING: &str = "*";

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,62}$").expect("valid regex"));

/// Whether `name` can be a role, a group, a person or either half of a permission.
pub fn valid_name(name: &str) -> bool {
    NAME.is_match(name)
}

/// The area of an extension's permissions: the first label of its id.
pub fn extension_area(extension_id: &str) -> &str {
    extension_id
        .split_once('.')
        .map_or(extension_id, |(label, _)| label)
}

/// Whether the forge itself, and no extension, owns the permissions of `area`.
pub fn is_core_area(area: &str) -> bool {
    CORE.iter()
        .any(|name| name.split_once('.').is_some_and(|(core, _)| core == area))
}

/// Permissions somebody holds. The forge's own are always spelled out, so that one can be taken
/// out of a wildcard; an extension's may be `*` or `<area>.*`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Permissions(BTreeSet<String>);

impl Permissions {
    /// Everything in a repository.
    pub fn all() -> Self {
        let mut all = Self::default();
        all.grant(EVERYTHING);
        all
    }

    /// Those that `names` spell, which configuration or [`Self::names`] gave.
    pub fn from_names<S: AsRef<str>>(names: &[S]) -> Self {
        Self(names.iter().map(|name| name.as_ref().to_owned()).collect())
    }

    fn grant(&mut self, permission: &str) {
        self.0.insert(REPOSITORY_READ.to_owned());
        let core = CORE
            .iter()
            .filter(|name| match permission.strip_suffix('*') {
                Some(prefix) => name.starts_with(prefix),
                None => **name == permission,
            });
        self.0.extend(core.map(|name| (*name).to_owned()));
        let area = permission.split('.').next().unwrap_or_default();
        if !is_core_area(area) {
            self.0.insert(permission.to_owned());
        }
    }

    /// Whether they include `permission`, `<area>.<name>`.
    pub fn allow(&self, permission: &str) -> bool {
        if self.0.contains(permission) {
            return true;
        }
        let Some((area, _)) = permission.split_once('.') else {
            return false;
        };
        !is_core_area(area)
            && (self.0.contains(EVERYTHING) || self.0.contains(&format!("{area}.*")))
    }

    /// Whether they are everything that a repository has.
    pub fn allow_everything(&self) -> bool {
        self.0.contains(EVERYTHING) && CORE.iter().all(|name| self.0.contains(*name))
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// These without `permission`, one of [`CORE`].
    #[must_use]
    pub fn without(mut self, permission: &str) -> Self {
        self.0.remove(permission);
        self
    }

    /// Only those of `kept`, all in [`CORE`], that these include.
    #[must_use]
    pub fn only(mut self, kept: &[&str]) -> Self {
        self.0.retain(|name| kept.contains(&name.as_str()));
        self
    }

    /// Each one, spelled as [`Self::from_names`] reads it.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    fn missing_from(&self, other: &Self) -> Vec<String> {
        if self.allow_everything() && !other.allow_everything() {
            return vec![EVERYTHING.to_owned()];
        }
        self.0
            .iter()
            .filter(|name| !other.0.contains(*name) && !other.allow(name))
            .cloned()
            .collect()
    }
}

/// Somebody named in `access.users`, with everything their roles and groups give them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// Their identity reference, in canonical form.
    pub identity: String,
    /// What they may do.
    pub permissions: Permissions,
}

/// The `access` field, resolved to people.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Access {
    /// Everybody it names, by the name it gives them.
    pub people: BTreeMap<String, Person>,
}

/// What a new `access` changes for one identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessChange {
    /// The name `access.users` gives them.
    pub name: String,
    /// Their identity reference.
    pub identity: String,
    /// Permissions they get.
    pub gains: Vec<String>,
    /// Permissions they no longer have.
    pub loses: Vec<String>,
}

impl Access {
    /// Whether it names nobody.
    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    /// What somebody with these canonical identity references may do. Two people it names may
    /// turn out to be one account, which then has the permissions of both.
    pub fn of<S: AsRef<str>>(&self, references: &[S]) -> Permissions {
        let mut held = Permissions::default();
        for person in self.people.values() {
            if references.iter().any(|r| r.as_ref() == person.identity) {
                held.0.extend(person.permissions.0.iter().cloned());
            }
        }
        held
    }

    /// The permissions of extensions it mentions, as (area, name or `*`).
    pub fn extension_permissions(&self) -> BTreeSet<(String, String)> {
        self.people
            .values()
            .flat_map(|person| person.permissions.names())
            .filter_map(|name| name.split_once('.'))
            .filter(|(area, _)| !is_core_area(area))
            .map(|(area, name)| (area.to_owned(), name.to_owned()))
            .collect()
    }

    /// Who gets or loses what when `next` replaces it. A new name for the same person changes
    /// nothing.
    pub fn changes(&self, next: &Self) -> Vec<AccessChange> {
        let by_identity = |access: &Self| -> BTreeMap<String, (String, Permissions)> {
            let people = access.people.iter();
            people
                .map(|(name, p)| (p.identity.clone(), (name.clone(), p.permissions.clone())))
                .collect()
        };
        let (before, after) = (by_identity(self), by_identity(next));
        let identities: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
        let nothing = Permissions::default();
        let mut changes: Vec<AccessChange> = identities
            .into_iter()
            .filter_map(|identity| {
                let (old, new) = (before.get(identity), after.get(identity));
                let held = old.map_or(&nothing, |(_, held)| held);
                let holds = new.map_or(&nothing, |(_, holds)| holds);
                let change = AccessChange {
                    name: new.or(old)?.0.clone(),
                    identity: identity.clone(),
                    gains: holds.missing_from(held),
                    loses: held.missing_from(holds),
                };
                (held != holds).then_some(change)
            })
            .collect();
        changes.sort_by(|a, b| a.name.cmp(&b.name));
        changes
    }
}

fn invalid<T>(message: String) -> Result<T, ConfigError> {
    Err(ConfigError::Invalid(message))
}

fn object(path: &str, value: Option<Value>) -> Result<Map<String, Value>, ConfigError> {
    match value {
        None => Ok(Map::new()),
        Some(Value::Object(fields)) => Ok(fields),
        Some(_) => invalid(format!("{path} is not a struct")),
    }
}

fn strings(path: &str, value: Option<Value>) -> Result<Vec<String>, ConfigError> {
    let items = match value {
        None => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return invalid(format!("{path} is not a list")),
    };
    items
        .into_iter()
        .map(|item| match item {
            Value::String(text) => Ok(text),
            other => invalid(format!("{path} has {other}, not a string")),
        })
        .collect()
}

fn named(path: &str, name: &str) -> Result<String, ConfigError> {
    if valid_name(name) {
        return Ok(format!("{path}.{name}"));
    }
    invalid(format!(
        "{path}: {name:?} is not a name (lower case letters, digits and -)"
    ))
}

fn closed(path: &str, fields: &Map<String, Value>, has: &str) -> Result<(), ConfigError> {
    match fields.keys().next() {
        Some(key) => invalid(format!("{path} has {key:?}: it has only {has}")),
        None => Ok(()),
    }
}

fn permissions(path: &str, value: Option<Value>) -> Result<Permissions, ConfigError> {
    let mut granted = Permissions::default();
    for permission in strings(path, value)? {
        let shaped = permission == EVERYTHING
            || permission
                .split_once('.')
                .is_some_and(|(area, name)| valid_name(area) && (name == "*" || valid_name(name)));
        if !shaped {
            return invalid(format!(
                "{path}: {permission:?} is not a permission such as \"branches.push\", \
                 \"pulls.*\" or \"*\""
            ));
        }
        if let Some((area, name)) = permission.split_once('.')
            && is_core_area(area)
            && name != "*"
            && !CORE.contains(&permission.as_str())
        {
            let known: Vec<_> = CORE
                .iter()
                .filter(|name| name.starts_with(&format!("{area}.")))
                .copied()
                .collect();
            return invalid(format!(
                "{path}: there is no permission {permission:?}, only {}",
                known.join(", ")
            ));
        }
        granted.grant(&permission);
    }
    Ok(granted)
}

/// What `roles` and `permissions` of a group or a person give together.
fn given(
    path: &str,
    fields: &mut Map<String, Value>,
    roles: &BTreeMap<String, Permissions>,
) -> Result<Permissions, ConfigError> {
    let mut held = permissions(&format!("{path}.permissions"), fields.remove("permissions"))?;
    for role in strings(&format!("{path}.roles"), fields.remove("roles"))? {
        let Some(gives) = roles.get(&role) else {
            return invalid(format!("{path}.roles: access.roles has no {role:?}"));
        };
        held.0.extend(gives.0.iter().cloned());
    }
    Ok(held)
}

/// Checks the `access` field.
pub(crate) fn check(value: Value) -> Result<Access, ConfigError> {
    let mut root = object("access", Some(value))?;
    let mut roles = BTreeMap::new();
    for (name, role) in object("access.roles", root.remove("roles"))? {
        let path = named("access.roles", &name)?;
        let mut role = object(&path, Some(role))?;
        let gives = permissions(&format!("{path}.permissions"), role.remove("permissions"))?;
        closed(&path, &role, "permissions")?;
        roles.insert(name, gives);
    }

    let mut access = Access::default();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for (name, user) in object("access.users", root.remove("users"))? {
        let path = named("access.users", &name)?;
        let mut user = object(&path, Some(user))?;
        let identity = match user.remove("identity") {
            Some(Value::String(text)) => match text.parse::<IdentityRef>() {
                Ok(identity) => identity.canonical(),
                Err(problem) => return invalid(format!("{path}.identity: {problem}")),
            },
            Some(other) => return invalid(format!("{path}.identity is {other}, not a string")),
            None => return invalid(format!("{path} has no identity")),
        };
        let permissions = given(&path, &mut user, &roles)?;
        closed(&path, &user, "identity, roles and permissions")?;
        if let Some(other) = names.insert(identity.clone(), name.clone()) {
            return invalid(format!(
                "access.users: {other} and {name} have the same identity"
            ));
        }
        access.people.insert(
            name,
            Person {
                identity,
                permissions,
            },
        );
    }

    for (name, group) in object("access.groups", root.remove("groups"))? {
        let path = named("access.groups", &name)?;
        let mut group = object(&path, Some(group))?;
        let gives = given(&path, &mut group, &roles)?;
        for member in strings(&format!("{path}.members"), group.remove("members"))? {
            let Some(person) = access.people.get_mut(&member) else {
                return invalid(format!("{path}.members: access.users has no {member:?}"));
            };
            person.permissions.0.extend(gives.0.iter().cloned());
        }
        closed(&path, &group, "members, roles and permissions")?;
    }
    closed("access", &root, "roles, groups and users")?;
    Ok(access)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn access(value: Value) -> Access {
        check(value).expect("valid")
    }

    fn sample() -> Value {
        json!({
            "roles": {
                "contributor": {"permissions": ["branches.push", "pulls.open", "builds.read"]},
                "moderator": {"permissions": ["issues.manage", "pulls.manage"]},
                "admin": {"permissions": ["*"]},
            },
            "groups": {
                "friends": {"members": ["alice", "bob"], "roles": ["contributor"]},
                "triage": {"members": ["bob"], "roles": ["moderator"], "permissions": ["builds.run"]},
            },
            "users": {
                "alice": {"identity": "example:sub:1"},
                "bob": {"identity": "example:email:Bob@Example.com"},
                "carol": {"identity": "example:sub:3", "roles": ["admin"]},
                "dave": {"identity": "example:sub:4"},
            },
        })
    }

    #[test]
    fn adds_up_roles_groups_and_own_permissions() {
        let access = access(sample());
        let alice = access.of(&["example:sub:1"]);
        assert!(alice.allow("branches.push") && alice.allow("pulls.open"));
        assert!(alice.allow("repository.read"), "any permission reads");
        for not in ["pulls.land", "builds.run", "tags.push", "access.change"] {
            assert!(!alice.allow(not), "{not}");
        }
        let bob = access.of(&["example:sub:2", "example:email:bob@example.com"]);
        assert!(
            bob.allow("branches.push") && bob.allow("issues.manage") && bob.allow("builds.run")
        );
        assert!(
            access.of(&["example:sub:4"]).is_empty(),
            "no role, no access"
        );
        assert!(access.of(&["example:sub:5"]).is_empty());
    }

    #[test]
    fn wildcards_cover_areas_and_everything() {
        let access = access(sample());
        let carol = access.of(&["example:sub:3"]);
        assert!(carol.allow_everything());
        assert!(carol.allow("access.change") && carol.allow("releases.publish"));
        let agent = carol.without(ACCESS_CHANGE);
        assert!(!agent.allow("access.change") && agent.allow("pulls.land"));
        assert!(!agent.allow_everything());

        let some = check(json!({"users": {"eve": {
            "identity": "example:sub:9", "permissions": ["builds.*", "pulls.*"],
        }}}))
        .expect("valid")
        .of(&["example:sub:9"]);
        assert!(some.allow("builds.trusted") && some.allow("pulls.land"));
        assert!(!some.allow("branches.push") && !some.allow("issues.manage"));
        let spelled: Vec<_> = some.names().collect();
        assert_eq!(Permissions::from_names(&spelled), some);
    }

    #[test]
    fn lists_the_extension_permissions_it_mentions() {
        let mentioned = access(sample()).extension_permissions();
        let mentioned: Vec<_> = mentioned.iter().map(|(a, n)| format!("{a}.{n}")).collect();
        assert_eq!(mentioned, ["issues.manage", "pulls.manage", "pulls.open"]);
    }

    #[test]
    fn says_who_gains_and_loses() {
        let before = access(sample());
        let mut next = sample();
        next["users"]["alicia"] = json!({"identity": "example:sub:1", "permissions": ["pulls.*"]});
        next["users"]
            .as_object_mut()
            .expect("users")
            .remove("alice");
        next["groups"]["friends"]["members"] = json!(["bob"]);
        next["users"]["dave"]["roles"] = json!(["admin"]);
        next["users"]["carol"]["roles"] = json!([]);
        let changes = before.changes(&access(next));
        let told: Vec<_> = changes
            .iter()
            .map(|c| (c.name.as_str(), c.gains.join(" "), c.loses.join(" ")))
            .collect();
        assert_eq!(
            told,
            [
                (
                    "alicia",
                    "pulls.*".to_owned(),
                    "branches.push builds.read".to_owned()
                ),
                ("carol", String::new(), "*".to_owned()),
                ("dave", "*".to_owned(), String::new()),
            ]
        );
        assert!(before.changes(&before).is_empty());
    }

    #[test]
    fn refuses_mistakes() {
        let user = |fields: Value| json!({"users": {"alice": fields}});
        for (value, expected) in [
            (json!([]), "access is not a struct"),
            (json!({"teams": {}}), "\"teams\""),
            (json!({"roles": {"Admin": {}}}), "not a name"),
            (
                json!({"roles": {"a": {"permissions": "x.y"}}}),
                "not a list",
            ),
            (
                json!({"roles": {"a": {"permissions": ["push"]}}}),
                "not a permission",
            ),
            (
                json!({"roles": {"a": {"permissions": ["branches.psuh"]}}}),
                "only branches.push",
            ),
            (json!({"roles": {"a": {"members": []}}}), "\"members\""),
            (user(json!({})), "has no identity"),
            (user(json!({"identity": "alice"})), "identity reference"),
            (
                user(json!({"identity": "example:sub:1", "roles": ["admin"]})),
                "access.roles has no \"admin\"",
            ),
            (
                json!({"groups": {"g": {"members": ["zed"]}}}),
                "access.users has no \"zed\"",
            ),
            (
                json!({"users": {
                    "a": {"identity": "example:email:A@b.c"},
                    "b": {"identity": "example:email:a@b.c"},
                }}),
                "a and b have the same identity",
            ),
        ] {
            let error = check(value.clone()).expect_err("refused").to_string();
            assert!(error.contains(expected), "{value}: {error}");
        }
    }
}
