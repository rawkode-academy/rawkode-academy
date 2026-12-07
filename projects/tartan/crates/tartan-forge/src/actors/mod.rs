//! The actor types and what they share.

pub(crate) mod extension;
pub(crate) mod forge;
pub(crate) mod group;
pub(crate) mod identity;
pub(crate) mod inbox;
pub(crate) mod installations;
#[cfg(feature = "legacy-org-seed")]
pub(crate) mod legacy;
pub(crate) mod repo;
pub(crate) mod revisions;
pub(crate) mod signing;
pub(crate) mod subscriber;

use anyhow::Result;
use rivetkit::SqliteDb;

/// The registered name of the [`extension::Extension`] actor type.
pub(crate) const EXTENSION: &str = "extension";
/// The registered name of the [`forge::Forge`] actor type.
pub(crate) const FORGE: &str = "forge";
/// The registered name of the [`identity::Identity`] actor type.
pub(crate) const IDENTITY: &str = tartan_identity_api::ACTOR_NAME;
/// The registered name of the [`inbox::Inbox`] actor type.
pub(crate) const INBOX: &str = "inbox";
/// The registered name of the [`group::Group`] actor type. It is still `org`, so a group
/// migrated from an org is the same Rivet actor (design D1).
pub(crate) const GROUP: &str = "org";
/// The registered name of the [`repo::Repo`] actor type.
pub(crate) const REPO: &str = "repo";
/// The registered name of the [`subscriber::Subscriber`] actor type.
pub(crate) const SUBSCRIBER: &str = "subscriber";

/// Runs each `;`-separated statement of `schema`.
pub(crate) async fn apply_schema(db: &SqliteDb, schema: &str) -> Result<()> {
    for statement in schema.split(';') {
        if !statement.trim().is_empty() {
            db.exec(statement).await?;
        }
    }
    Ok(())
}

/// Whether the actor's database has a table named `name`.
pub(crate) async fn table_exists(db: &SqliteDb, name: &str) -> Result<bool> {
    let result = db
        .query(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
            Some(vec![crate::sql::param_text(name)]),
        )
        .await?;
    Ok(!result.rows.is_empty())
}

/// Declares an actor's action set, adding [`legacy::LegacySeed`] in builds with the
/// `legacy-org-seed` test-support feature, so release builds cannot seed an org-based forge.
macro_rules! action_set {
    ($name:ident = [$($action:ty),+ $(,)?]) => {
        #[cfg(feature = "legacy-org-seed")]
        pub(crate) type $name = ($($action,)+ crate::actors::legacy::LegacySeed,);
        #[cfg(not(feature = "legacy-org-seed"))]
        pub(crate) type $name = ($($action,)+);
    };
}
pub(crate) use action_set;

/// The first segment of the actor's key, which every Tartan actor is addressed by.
pub(crate) fn key_id(key: &rivetkit::ActorKey) -> Result<String> {
    match key.first() {
        Some(rivetkit::ActorKeySegment::String(id)) => Ok(id.clone()),
        other => Err(anyhow::anyhow!(
            "expected a string actor key, got {other:?}"
        )),
    }
}
