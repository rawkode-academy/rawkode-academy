//! What a principal may do in one repository: the forge's rights ([`crate::Rights`]) and what
//! the `access` of the repository's applied `tartan.cue` gives them there.
//!
//! The forge's owners may do everything everywhere. Anyone else has the permissions of the
//! `access` they are named in, whatever the forge's `readers` and `participants` say, and only
//! those people see a private repository. The repository is asked on every request, so a removed
//! permission is gone as soon as the change is applied.

use axum::Json;
use tartan_config::access::{ACCESS_CHANGE, Access, BUILDS_READ, Permissions, REPOSITORY_READ};
use tartan_forge::{
    AccessDifference, NodeInfo, ObjectNotServed, RepoStatusQuery, access_difference, repo_handle,
};

use crate::ApiError;
use crate::access::{Principal, PrincipalKind, Rights};
use crate::code_routes::is_full_sha;
use crate::gateway::GatewayState;

/// The permissions that change nothing, which a read-only credential keeps.
const READING: [&str; 2] = [REPOSITORY_READ, BUILDS_READ];

/// What a token with only the `read` scope is given: builds were never part of it.
const READING_SCOPE: [&str; 1] = [REPOSITORY_READ];

/// What a credential may be used for, whatever the account behind it may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reach {
    /// Reading.
    pub read: bool,
    /// Changing things.
    pub change: bool,
}

impl Reach {
    /// A person's own session.
    pub const FULL: Reach = Reach {
        read: true,
        change: true,
    };
    /// A credential that only reads.
    pub const READING: Reach = Reach {
        read: true,
        change: false,
    };
}

/// `principal` as it is in `repo`, or `None` when it may not know that `repo` exists.
pub(crate) async fn in_repo(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
) -> Result<Option<Principal>, ApiError> {
    if principal.owner {
        return Ok(Some(principal.as_owner()));
    }
    let status = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoStatusQuery {})
        .await?;
    Ok(principal.within(status.private, &status.access))
}

/// What the commit `to` changes about who may do what in `repo`, compared with `from`.
pub(crate) async fn access_changes(
    state: &GatewayState,
    repo: &NodeInfo,
    from: Option<String>,
    to: Option<String>,
) -> Result<Json<AccessDifference>, ApiError> {
    let (Some(from), Some(to)) = (from, to) else {
        return Err(ApiError::BadRequest(
            "from and to are commit ids".to_owned(),
        ));
    };
    if !is_full_sha(&from) || !is_full_sha(&to) {
        return Err(ApiError::BadRequest("expected full commit ids".to_owned()));
    }
    let (owner, name) = crate::code_routes::location(repo)?;
    let applied = repo_handle(&state.client, &repo.id, repo.pool.clone())?
        .send(RepoStatusQuery {})
        .await?
        .access;
    let difference = access_difference((&owner, &name), &from, &to, &applied)
        .await
        .map_err(|error| match error.downcast_ref::<ObjectNotServed>() {
            Some(_) => ApiError::NotFound(format!("commit {from} or {to}")),
            None => ApiError::Unavailable(error),
        })?;
    Ok(Json(difference))
}

/// [`in_repo`], with the 404 of an unknown path for a repository it may not know of.
pub(crate) async fn known_repo(
    state: &GatewayState,
    principal: &Principal,
    repo: &NodeInfo,
) -> Result<Principal, ApiError> {
    in_repo(state, principal, repo)
        .await?
        .ok_or_else(|| ApiError::NotFound(format!("repository {}", repo.path)))
}

impl Principal {
    /// An owner in any repository. An agent never changes who has access, even for an owner.
    pub(crate) fn as_owner(&self) -> Principal {
        let mut here = self.clone();
        here.permissions = if self.rights.write {
            self.for_kind(Permissions::all())
        } else if self.rights.read {
            self.for_kind(Permissions::all().only(&READING_SCOPE))
        } else {
            Permissions::default()
        };
        here
    }

    /// This principal, not an owner, in a repository with this `access`.
    pub(crate) fn within(&self, private: bool, access: &Access) -> Option<Principal> {
        let given = access.of(&self.references);
        let named = !given.is_empty();
        if private && !named {
            return None;
        }
        let everything = given.allow_everything();
        let does_more = given.names().any(|name| !READING.contains(&name));
        let mut here = self.clone();
        here.rights = Rights {
            read: self.rights.read || (self.reach.read && named),
            participate: self.rights.participate || (self.reach.change && does_more),
            write: self.reach.change && everything,
            admin: false,
        };
        here.permissions = self.for_kind(if self.reach.change {
            given
        } else {
            given.only(&READING_SCOPE)
        });
        Some(here)
    }

    /// Of `permissions`, those that this kind of credential passes on.
    fn for_kind(&self, permissions: Permissions) -> Permissions {
        match &self.kind {
            // The one tool it was granted comes on top of plain reading.
            PrincipalKind::Token {
                tool_grant: Some(_),
                ..
            } => Permissions::default(),
            PrincipalKind::Token { .. } => permissions.without(ACCESS_CHANGE),
            PrincipalKind::Session { .. } => permissions,
            PrincipalKind::Guest => Permissions::default(),
        }
    }

    /// The same principal, only reading.
    #[must_use]
    pub(crate) fn only_reading(mut self) -> Principal {
        self.rights = Rights {
            read: self.rights.read,
            ..Rights::NONE
        };
        self.reach.change = false;
        self.permissions = self.permissions.only(&READING);
        self
    }

    /// Whether it has any of `permissions`.
    pub(crate) fn may(&self, permissions: &[&str]) -> bool {
        permissions.iter().any(|name| self.permissions.allow(name))
    }

    /// The rights and permissions as extensions are told them.
    pub(crate) fn told(&self) -> Vec<String> {
        let rights = self.rights.names().into_iter();
        rights
            .chain(self.permissions.names())
            .map(str::to_owned)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tartan_config::access::{BRANCHES_PUSH, BUILDS_RUN};
    use tartan_identity_api::SessionKind;

    use super::*;

    const ALICE: &str = "example:sub:alice";

    fn session() -> PrincipalKind {
        PrincipalKind::Session {
            id: "s".to_owned(),
            kind: SessionKind::Browser,
        }
    }

    fn token() -> PrincipalKind {
        PrincipalKind::Token {
            id: "t".to_owned(),
            repos: None,
            tool_grant: None,
        }
    }

    fn person(kind: PrincipalKind, rights: Rights, reach: Reach) -> Principal {
        Principal {
            account: "acct_1".to_owned(),
            name: None,
            did: None,
            references: vec![ALICE.to_owned()],
            kind,
            rights,
            owner: false,
            reach,
            permissions: Permissions::default(),
        }
    }

    fn giving(names: &[&str]) -> Access {
        serde_json::from_value(json!({
            "alice": {"identity": ALICE, "permissions": names},
        }))
        .expect("an access")
    }

    const READER: Rights = Rights {
        read: true,
        ..Rights::NONE
    };

    #[test]
    fn a_private_repository_is_known_only_to_people_it_names() {
        let reader = person(session(), READER, Reach::FULL);
        assert!(reader.within(true, &Access::default()).is_none());
        assert_eq!(
            reader.within(false, &Access::default()).map(|p| p.rights),
            Some(READER)
        );
        let stranger = person(session(), Rights::NONE, Reach::FULL);
        let named = stranger
            .within(true, &giving(&[REPOSITORY_READ]))
            .expect("named");
        assert_eq!(named.rights, READER);
    }

    #[test]
    fn a_contributor_participates_and_does_not_write() {
        let access = giving(&[REPOSITORY_READ, BRANCHES_PUSH, BUILDS_READ]);
        let here = person(session(), READER, Reach::FULL)
            .within(false, &access)
            .expect("public");
        assert!(here.rights.participate && !here.rights.write && !here.rights.admin);
        assert!(here.permissions.allow(BRANCHES_PUSH) && !here.permissions.allow(BUILDS_RUN));
    }

    #[test]
    fn a_token_has_no_more_than_its_scopes_and_never_changes_access() {
        let mut everything: Vec<&str> = tartan_config::access::CORE.to_vec();
        everything.push("*");
        let access = giving(&everything);
        let reads = person(token(), READER, Reach::READING)
            .within(false, &access)
            .expect("public");
        assert_eq!(reads.told(), ["read", REPOSITORY_READ]);
        let writes = person(token(), READER, Reach::FULL)
            .within(false, &access)
            .expect("public");
        assert!(writes.rights.write && !writes.rights.admin);
        assert!(!writes.permissions.allow(ACCESS_CHANGE));
        assert!(writes.permissions.allow("pulls.land"));

        let mut owner = person(token(), Rights::ALL, Reach::FULL);
        owner.owner = true;
        assert!(!owner.as_owner().permissions.allow(ACCESS_CHANGE));
        owner.kind = session();
        assert!(owner.as_owner().permissions.allow(ACCESS_CHANGE));
        assert_eq!(
            owner.as_owner().only_reading().told(),
            ["read", BUILDS_READ, REPOSITORY_READ]
        );
    }
}
