//! Typed handles to the actors, for the gateway and for actors calling each other.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use rivetkit::client::{Client, GetOptions, GetOrCreateOptions};
use rivetkit::prelude::{Action, Actor};
use rivetkit::{Handler, IntoActorKey};
use serde_json::Value;
use tracing::Instrument as _;

use crate::actors::{
    CI_CONTROL, CI_LEDGER, EXTENSION, FORGE, GROUP, IDENTITY, INBOX, REPO, SUBSCRIBER,
};
use crate::services::services;
use crate::{CiControl, CiLedger, Extension, Forge, Group, Identity, Inbox, Repo, Subscriber};

/// How the engine refuses a call when the actor fell asleep as the call arrived. The actor never
/// saw it, so it can be repeated. No other refusal is as clear: `actor/stopping` is also the answer
/// to a call that was cut off halfway.
const NEVER_ARRIVED: &str = "(guard/actor_stopped_while_waiting)";
/// How often such a call is repeated.
const REPEATS: u32 = 5;
const FIRST_PAUSE: Duration = Duration::from_millis(25);

/// A typed handle that repeats calls that never arrived, and times every call from the caller's
/// side. `tartan.actor.rpc.duration` starts when the actor's handler does, so what
/// `tartan.actor.call.duration` has on top is the engine: finding the actor, starting it if it
/// sleeps, and carrying the call there and back.
pub struct TypedActorHandle<A: Actor> {
    inner: rivetkit::TypedActorHandle<A>,
    actor: &'static str,
}

impl<A: Actor> TypedActorHandle<A> {
    /// Whether the actor exists. Only for a handle that would not create it.
    pub(crate) async fn exists(&self) -> Result<bool> {
        Ok(self.inner.inner().resolve_optional().await?.is_some())
    }

    /// Calls the actor with `action` and waits for its answer.
    pub async fn send<M>(&self, action: M) -> Result<M::Output>
    where
        A: Handler<M>,
        M: Action,
    {
        let started = Instant::now();
        let span = tracing::info_span!(
            "actor.call",
            otel.name = %format_args!("call {}/{}", self.actor, M::NAME),
            otel.kind = "client",
            actor = self.actor,
            action = M::NAME,
            otel.status_code = tracing::field::Empty,
        );
        // Boxed, because actors hold many calls in one future.
        let result = Box::pin(self.call(&action)).instrument(span.clone()).await;
        if result.is_err() {
            span.record("otel.status_code", "ERROR");
        }
        tartan_telemetry::metrics().record_actor_call(
            self.actor,
            M::NAME,
            started.elapsed(),
            result.is_ok(),
        );
        result
    }

    async fn call<M: Action>(&self, action: &M) -> Result<M::Output> {
        // As Rivet's own typed handle passes them.
        let args = match serde_json::to_value(action).context("write an action's arguments")? {
            Value::Array(args) => args,
            Value::Null => Vec::new(),
            argument => vec![argument],
        };
        let mut repeats = 0;
        let output = loop {
            match self.inner.inner().action(M::NAME, args.clone()).await {
                Err(error) if repeats < REPEATS && never_arrived(&error) => {
                    tracing::debug!(actor = self.actor, action = M::NAME, "it fell asleep");
                    tokio::time::sleep(FIRST_PAUSE * 2_u32.pow(repeats)).await;
                    repeats += 1;
                }
                answer => break answer?,
            }
        };
        serde_json::from_value(output).context("read an action's answer")
    }
}

/// The client gives errors as text only.
fn never_arrived(error: &anyhow::Error) -> bool {
    error
        .to_string()
        .starts_with(&format!("action failed {NEVER_ARRIVED}:"))
}

/// [`rivetkit::TypedClientExt`], with handles that time their calls.
pub(crate) trait TypedClientExt {
    fn get_typed<A: Actor>(
        &self,
        name: &'static str,
        key: impl IntoActorKey,
        options: GetOptions,
    ) -> Result<TypedActorHandle<A>>;

    fn get_or_create_typed<A: Actor>(
        &self,
        name: &'static str,
        key: impl IntoActorKey,
        options: GetOrCreateOptions,
    ) -> Result<TypedActorHandle<A>>;
}

impl TypedClientExt for Client {
    fn get_typed<A: Actor>(
        &self,
        name: &'static str,
        key: impl IntoActorKey,
        options: GetOptions,
    ) -> Result<TypedActorHandle<A>> {
        Ok(TypedActorHandle {
            inner: rivetkit::TypedClientExt::get_typed(self, name, key, options)?,
            actor: name,
        })
    }

    fn get_or_create_typed<A: Actor>(
        &self,
        name: &'static str,
        key: impl IntoActorKey,
        options: GetOrCreateOptions,
    ) -> Result<TypedActorHandle<A>> {
        Ok(TypedActorHandle {
            inner: rivetkit::TypedClientExt::get_or_create_typed(self, name, key, options)?,
            actor: name,
        })
    }
}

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
