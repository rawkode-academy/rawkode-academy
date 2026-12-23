//! What a caller may do in one extension.

use std::collections::BTreeSet;

use tartan_config::access::{CORE, Permissions, extension_area};

use crate::{GitPermission, Manifest, Right};

/// The permission that stands for the `write` right in an extension whose manifest declares no
/// permissions of its own.
pub const FALLBACK_PERMISSION: &str = "write";

/// A caller's rights in one extension: how much of the forge they may change, the extension's
/// own permissions that they have, and the forge's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Held {
    levels: BTreeSet<Right>,
    names: BTreeSet<String>,
}

impl Held {
    /// What `rights`, as the gateway sends them, come to in the extension of `manifest`: the
    /// names of [`Right`], which hold everywhere, and permissions of the repository's `access`.
    pub fn new<S: AsRef<str>>(rights: &[S], manifest: &Manifest) -> Self {
        Self::of(rights, &manifest.id, manifest.access.keys())
    }

    /// The same for the extension `id`, whose manifest declares the permissions `declared`.
    pub fn of<'a, S: AsRef<str>>(
        rights: &[S],
        id: &str,
        declared: impl Iterator<Item = &'a String>,
    ) -> Self {
        let mut levels = Right::set(rights);
        let given = Permissions::from_names(rights);
        let area = extension_area(id);
        let has = |name: &str| given.allow(&format!("{area}.{name}"));
        // `<area>.*` includes a name that nothing declares.
        if has(FALLBACK_PERMISSION) {
            levels.insert(Right::Write);
        }
        let writes = levels.contains(&Right::Write);
        if writes {
            levels.extend([Right::Read, Right::Participate]);
        }
        let own = declared.filter(|name| writes || has(name));
        let core = CORE.iter().filter(|name| given.allow(name));
        Self {
            names: own
                .cloned()
                .chain(core.map(|name| (*name).to_owned()))
                .collect(),
            levels,
        }
    }

    /// Whether they may do what needs `right`, or any one permission of `allow`: a name of the
    /// extension's own, or one of the forge's such as `builds.run`.
    pub fn allows(&self, right: Right, allow: &[String]) -> bool {
        self.levels.contains(&right) || allow.iter().any(|name| self.names.contains(name))
    }

    /// Whether they have the permission `name`, or the `write` right.
    pub fn has(&self, name: &str) -> bool {
        self.levels.contains(&Right::Write) || self.names.contains(name)
    }

    /// Whether the extension may use `git`, which takes `right`, for them.
    pub fn may_git(&self, git: GitPermission, right: Right, manifest: &Manifest) -> bool {
        self.levels.contains(&right)
            || manifest.access.iter().any(|(name, permission)| {
                permission.git.contains(&git) && self.names.contains(name)
            })
    }

    /// The names an extension sees in `slot-context.rights`.
    pub fn rights(&self) -> Vec<String> {
        let levels = self.levels.iter().map(|right| right.as_str().to_owned());
        levels.chain(self.names.iter().cloned()).collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn manifest(access: serde_json::Value) -> Manifest {
        let manifest = json!({
            "id": "pulls.tartan.rawkode.academy", "name": "Pulls", "version": "1.0.0",
            "api": crate::EXTENSION_API, "storage": {"scope": "repo"},
            "permissions": {"git": ["update", "read"]},
            "access": access,
        });
        Manifest::parse(manifest.to_string().as_bytes()).expect("valid")
    }

    fn declaring() -> Manifest {
        manifest(json!({
            "open": {"description": "Open them"},
            "land": {"description": "Land them", "git": ["update"]},
        }))
    }

    #[test]
    fn a_permission_does_as_well_as_the_right_where_the_manifest_says_so() {
        let manifest = declaring();
        let held = Held::new(
            &["read", "participate", "pulls.open", "builds.run"],
            &manifest,
        );
        let open = ["open".to_owned()];
        assert!(held.allows(Right::Write, &open));
        assert!(!held.allows(Right::Write, &[]));
        assert!(!held.allows(Right::Write, &["land".to_owned()]));
        assert!(held.allows(Right::Write, &["builds.run".to_owned()]));
        assert!(!held.may_git(GitPermission::Update, Right::Write, &manifest));
        assert_eq!(held.rights(), ["read", "participate", "builds.run", "open"]);

        let lands = Held::new(&["read", "pulls.land"], &manifest);
        assert!(lands.may_git(GitPermission::Update, Right::Write, &manifest));
        assert!(!lands.allows(Right::Participate, &open));
    }

    #[test]
    fn wildcards_and_the_write_right_are_every_permission() {
        let manifest = declaring();
        for rights in [
            &["read", "*"][..],
            &["read", "pulls.*"],
            &["read", "participate", "write"],
        ] {
            let held = Held::new(rights, &manifest);
            assert!(held.allows(Right::Write, &[]), "{rights:?}");
            assert!(held.has("land") && held.has("open"), "{rights:?}");
            assert!(!held.allows(Right::Admin, &[]), "{rights:?}");
        }
        let other = Held::new(&["read", "issues.*"], &manifest);
        assert!(!other.has("open"));
    }

    #[test]
    fn an_extension_without_permissions_has_write() {
        let plain = manifest(json!({}));
        assert!(Held::new(&["read", "pulls.write"], &plain).allows(Right::Write, &[]));
        assert!(!Held::new(&["read", "pulls.open"], &plain).allows(Right::Write, &[]));
    }
}
