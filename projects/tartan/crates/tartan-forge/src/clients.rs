//! Typed handles to the actors, for the gateway and for actors calling each other.

use anyhow::Result;
use rivetkit::TypedActorHandle;
use rivetkit::TypedClientExt;
use rivetkit::client::{Client, GetOptions, GetOrCreateOptions};

use crate::actors::{
    CI_CONTROL, CI_LEDGER, EXTENSION, FORGE, GROUP, IDENTITY, INBOX, REPO, SUBSCRIBER,
};
use crate::services::services;
use crate::{CiControl, CiLedger, Extension, Forge, Group, Identity, Inbox, Repo, Subscriber};

/// The forge's single [`Forge`] actor.
pub fn forge_handle(client: &Client) -> Result<TypedActorHandle<Forge>> {
    let forge_id = services()?.forge_id.as_str();
    client.get_or_create_typed::<Forge>(FORGE, [forge_id], GetOrCreateOptions::default())
}

/// The forge's single [`Identity`] actor. It always runs in the default pool.
pub fn identity_handle(client: &Client) -> Result<TypedActorHandle<Identity>> {
    let forge_id = services()?.forge_id.as_str();
    client.get_or_create_typed::<Identity>(IDENTITY, [forge_id], GetOrCreateOptions::default())
}

/// The [`Group`] actor `group_id`, created in `pool` (the client's pool when `None`) if it does
/// not exist yet.
pub fn group_handle(
    client: &Client,
    group_id: &str,
    pool: Option<String>,
) -> Result<TypedActorHandle<Group>> {
    client.get_or_create_typed::<Group>(GROUP, [group_id], in_pool(pool))
}

/// The [`Repo`] actor `repo_id`, created in `pool` if it does not exist yet.
pub fn repo_handle(
    client: &Client,
    repo_id: &str,
    pool: Option<String>,
) -> Result<TypedActorHandle<Repo>> {
    client.get_or_create_typed::<Repo>(REPO, [repo_id], in_pool(pool))
}

/// The [`Extension`] actor of installation `installation_id`, created in `pool` if it does not
/// exist yet.
pub fn extension_handle(
    client: &Client,
    installation_id: &str,
    pool: Option<String>,
) -> Result<TypedActorHandle<Extension>> {
    client.get_or_create_typed::<Extension>(EXTENSION, [installation_id], in_pool(pool))
}

/// The [`Subscriber`] actor `name` of this forge.
pub fn subscriber_handle(client: &Client, name: &str) -> Result<TypedActorHandle<Subscriber>> {
    let forge_id = services()?.forge_id.as_str();
    client.get_or_create_typed::<Subscriber>(
        SUBSCRIBER,
        [forge_id, name],
        GetOrCreateOptions::default(),
    )
}

/// The [`Inbox`] actor of this forge.
pub fn inbox_handle(client: &Client) -> Result<TypedActorHandle<Inbox>> {
    let forge_id = services()?.forge_id.as_str();
    client.get_or_create_typed::<Inbox>(INBOX, [forge_id], GetOrCreateOptions::default())
}

/// The forge-wide [`CiControl`] actor of this forge.
pub fn ci_control_handle(client: &Client) -> Result<TypedActorHandle<CiControl>> {
    let forge_id = services()?.forge_id.as_str();
    client.get_or_create_typed::<CiControl>(CI_CONTROL, [forge_id], GetOrCreateOptions::default())
}

/// The per-repository [`CiLedger`] actor keyed by immutable `repo_id`.
pub fn ci_ledger_handle(
    client: &Client,
    repo_id: &str,
    pool: Option<String>,
) -> Result<TypedActorHandle<CiLedger>> {
    client.get_or_create_typed::<CiLedger>(CI_LEDGER, [repo_id], in_pool(pool))
}

/// Looks up an existing [`Group`] actor without creating it (avoids resurrecting deleted actors).
pub(crate) fn existing_group_handle(
    client: &Client,
    group_id: &str,
) -> Result<TypedActorHandle<Group>> {
    client.get_typed::<Group>(GROUP, [group_id], GetOptions::default())
}

/// Looks up an existing [`Repo`] actor without creating it (avoids resurrecting deleted actors).
pub(crate) fn existing_repo_handle(
    client: &Client,
    repo_id: &str,
) -> Result<TypedActorHandle<Repo>> {
    client.get_typed::<Repo>(REPO, [repo_id], GetOptions::default())
}

/// Looks up an existing [`Extension`] actor without creating it.
pub(crate) fn existing_extension_handle(
    client: &Client,
    installation_id: &str,
) -> Result<TypedActorHandle<Extension>> {
    client.get_typed::<Extension>(EXTENSION, [installation_id], GetOptions::default())
}

/// Looks up an existing [`Subscriber`] actor without creating it.
pub(crate) fn existing_subscriber_handle(
    client: &Client,
    name: &str,
) -> Result<TypedActorHandle<Subscriber>> {
    let forge_id = services()?.forge_id.as_str();
    client.get_typed::<Subscriber>(SUBSCRIBER, [forge_id, name], GetOptions::default())
}

/// Looks up an existing [`CiLedger`] actor without creating it.
pub(crate) fn existing_ci_ledger_handle(
    client: &Client,
    repo_id: &str,
) -> Result<TypedActorHandle<CiLedger>> {
    client.get_typed::<CiLedger>(CI_LEDGER, [repo_id], GetOptions::default())
}

fn in_pool(pool: Option<String>) -> GetOrCreateOptions {
    GetOrCreateOptions {
        pool_name: pool,
        ..GetOrCreateOptions::default()
    }
}
