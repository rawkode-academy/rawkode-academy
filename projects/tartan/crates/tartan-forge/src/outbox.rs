//! Delivery of an actor's events to subscribers.
//!
//! Each source keeps, per subscriber, the last sequence number it delivered (`_tartan_deliveries`). A
//! flush sends every newer event that matches the subscriber's pattern through the subscriber's
//! `deliver` action and moves the cursor only once the subscriber has stored them, so delivery is
//! in order and at least once. A failed flush is retried by a scheduled `flush` action.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rivetkit::prelude::*;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::actors::extension::DeliverEvents;
use crate::actors::subscriber::Deliver;
use crate::event_log::read;
use crate::sql::{integer, param_integer, param_text};
use crate::{
    EventPattern, ListRecipients, Recipient, extension_handle, inbox_handle, subscriber_handle,
};

/// The most events sent to a subscriber in one call.
const BATCH: u32 = 100;

/// How long a source waits before retrying a failed delivery.
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// Delivers any events not yet delivered. Every event source handles it; the source also
/// schedules it to retry a failed delivery.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Flush {}

impl Action for Flush {
    type Output = ();

    const NAME: &'static str = "flush";
}

/// Flushes a repository and every extension installed on it: the sources a repository's
/// installation receives events from. Sent when an installation subscribes, so it receives the
/// history it matches without waiting for the next event.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FlushTree {}

impl Action for FlushTree {
    type Output = ();

    const NAME: &'static str = "flushTree";
}

/// The delivery state of one event source.
#[derive(Debug)]
pub(crate) struct Outbox {
    source: String,
    // The repository the source belongs to, once known: the repository itself, or an extension
    // installed on it. Installations on that repository receive its events.
    repo: std::sync::Mutex<Option<String>>,
    // The project of the installation the source is, `""` for the repository's own
    // installations; the repository itself has none, and reaches every project.
    project: std::sync::Mutex<String>,
    // Where an event's data names the project it concerns (JSON pointers, the first present
    // wins), for a source whose
    // events each concern one project, like the CI ledger's runs: an installation on a project
    // then receives only that project's events. Events that name none reach every project.
    event_project: std::sync::Mutex<&'static [&'static str]>,
    // One flush at a time per source, so a subscriber sees each source's events in order.
    flushing: Mutex<()>,
}

impl Outbox {
    /// The outbox of the source named `source` (see [`crate::Envelope::source`]).
    pub(crate) fn new(source: String) -> Arc<Self> {
        Arc::new(Self {
            source,
            repo: std::sync::Mutex::new(None),
            project: std::sync::Mutex::new(String::new()),
            event_project: std::sync::Mutex::new(&[]),
            flushing: Mutex::new(()),
        })
    }

    /// Records the repository the source belongs to.
    pub(crate) fn set_repo(&self, repo_id: String) {
        *self
            .repo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(repo_id);
    }

    /// Records the project of the installation the source is.
    pub(crate) fn set_project(&self, project: String) {
        *self
            .project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = project;
    }

    /// Records where each event's data names the project it concerns: JSON pointers such as
    /// `/run/project_name`, the first present wins.
    pub(crate) fn set_event_project(&self, pointers: &'static [&'static str]) {
        *self
            .event_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = pointers;
    }

    /// Whether `event` goes to an installation on `project` (`""`: the repository's own): the
    /// repository's installations receive every event, a project's those that concern it or
    /// name no project.
    fn concerns(&self, data: &serde_json::Value, project: &str) -> bool {
        if project.is_empty() {
            return true;
        }
        let pointers = *self
            .event_project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pointers
            .iter()
            .find_map(|pointer| data.pointer(pointer).and_then(serde_json::Value::as_str))
            .is_none_or(|named| named == project)
    }

    fn project(&self) -> String {
        self.project
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn repo(&self) -> Option<String> {
        self.repo
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Whether events of this source go to `installation_id`, an installation on project
    /// `project` (`""`: the repository's own) of repository `repo_id`: the source belongs to
    /// that repository and is not the installation itself, so an extension that emits what it
    /// subscribes to cannot feed itself. The repository's own events reach every project; an
    /// installation's reach only the installations of its project.
    fn reaches(&self, installation_id: &str, repo_id: &str, project: &str) -> bool {
        if self.repo().as_deref() != Some(repo_id) {
            return false;
        }
        match self.source.strip_prefix("extension:") {
            None => true,
            Some(own) => own != installation_id && self.project() == project,
        }
    }

    /// Flushes in the background, and schedules a retry if delivery fails.
    pub(crate) fn flush_later<A>(self: &Arc<Self>, ctx: &Ctx<A>, subscribers: SubscriberSource)
    where
        A: Actor + Handler<Flush>,
    {
        let outbox = Arc::clone(self);
        let ctx = ctx.clone();
        ctx.clone().wait_until(async move {
            if let Err(error) = outbox.flush(&ctx, subscribers).await {
                tracing::warn!(source = %outbox.source, %error, "event delivery failed; retrying");
                outbox.schedule_retry(&ctx).await;
            }
        });
    }

    /// Delivers every undelivered event to every subscriber. An error means at least one
    /// subscriber was not reached; the others were.
    pub(crate) async fn flush<A: Actor>(
        &self,
        ctx: &Ctx<A>,
        subscribers: SubscriberSource,
    ) -> Result<()> {
        let _flushing = self.flushing.lock().await;
        let recipients = match subscribers {
            SubscriberSource::Known(list) => list,
            SubscriberSource::Forge => {
                crate::forge_handle(&ctx.client()?)?
                    .send(ListRecipients {})
                    .await?
            }
        };
        let mut failure = None;
        for recipient in &recipients {
            if let Err(error) = self.deliver_to(ctx, recipient).await {
                tracing::warn!(source = %self.source, recipient = %recipient.delivery_key(),
                    %error, "delivery failed");
                failure = Some(error);
            }
        }
        failure.map_or(Ok(()), Err)
    }

    async fn deliver_to<A: Actor>(&self, ctx: &Ctx<A>, recipient: &Recipient) -> Result<()> {
        let every: EventPattern = ">".parse()?;
        let (pattern, project) = match recipient {
            Recipient::Inbox => (&every, ""),
            Recipient::Store { subscriber } => (&subscriber.pattern, ""),
            Recipient::Installation {
                installation_id,
                pattern,
                repo_id,
                project,
                ..
            } => {
                if !self.reaches(installation_id, repo_id, project) {
                    return Ok(());
                }
                (pattern, project.as_str())
            }
        };
        let key = recipient.delivery_key();
        loop {
            let cursor = self.cursor(ctx, &key).await?;
            let events = read(ctx.sql(), &self.source, cursor, BATCH).await?;
            let Some(last) = events.last().map(|event| event.seq) else {
                return Ok(());
            };
            let matching: Vec<_> = events
                .into_iter()
                .filter(|event| pattern.matches(&event.kind) && self.concerns(&event.data, project))
                .collect();
            if !matching.is_empty() {
                let client = ctx.client()?;
                match recipient {
                    Recipient::Inbox => {
                        inbox_handle(&client)?
                            .send(Deliver {
                                source: self.source.clone(),
                                after: cursor,
                                through: last,
                                events: matching,
                            })
                            .await?;
                    }
                    Recipient::Store { subscriber } => {
                        subscriber_handle(&client, subscriber.name.as_str())?
                            .send(Deliver {
                                source: self.source.clone(),
                                after: cursor,
                                through: last,
                                events: matching,
                            })
                            .await?;
                    }
                    Recipient::Installation {
                        installation_id,
                        pool,
                        ..
                    } => {
                        extension_handle(&client, installation_id, pool.clone())?
                            .send(DeliverEvents {
                                source: self.source.clone(),
                                events: matching,
                            })
                            .await?;
                    }
                }
            }
            self.set_cursor(ctx, &key, last).await?;
        }
    }

    async fn cursor<A: Actor>(&self, ctx: &Ctx<A>, subscriber: &str) -> Result<u64> {
        let result = ctx
            .sql()
            .query(
                "SELECT seq FROM _tartan_deliveries WHERE subscriber = ?",
                Some(vec![param_text(subscriber)]),
            )
            .await?;
        match result.rows.first() {
            Some(row) => Ok(u64::try_from(integer(row, 0)?)?),
            None => Ok(0),
        }
    }

    async fn set_cursor<A: Actor>(&self, ctx: &Ctx<A>, subscriber: &str, seq: u64) -> Result<()> {
        ctx.sql()
            .execute(
                "INSERT INTO _tartan_deliveries (subscriber, seq) VALUES (?, ?)
                 ON CONFLICT (subscriber) DO UPDATE SET seq = MAX(seq, excluded.seq)",
                Some(vec![
                    param_text(subscriber),
                    param_integer(i64::try_from(seq)?),
                ]),
            )
            .await?;
        Ok(())
    }

    async fn schedule_retry<A: Actor>(&self, ctx: &Ctx<A>) {
        let scheduled = match rivetkit::action::encode_positional(&Flush {}) {
            Ok(args) => ctx.schedule().after(RETRY_AFTER, Flush::NAME, &args).await,
            Err(error) => Err(error),
        };
        if let Err(error) = scheduled {
            tracing::error!(source = %self.source, %error, "could not schedule a delivery retry");
        }
    }
}

/// Where a flush finds the subscribers.
#[derive(Clone, Debug)]
pub(crate) enum SubscriberSource {
    /// Ask the forge actor.
    Forge,
    /// This list; the forge actor passes its own.
    Known(Vec<Recipient>),
}

#[cfg(test)]
mod tests {
    use super::Outbox;

    #[test]
    fn forge_wide_sources_never_reach_an_installation() {
        // The identity actor never belongs to a repository, so no installation on any
        // repository receives its events.
        let identity = Outbox::new("identity".to_owned());
        assert!(!identity.reaches("installation-1", "repo-1", ""));
    }

    #[test]
    fn a_repository_reaches_its_own_installations_only() {
        let repo = Outbox::new("repo:repo-1".to_owned());
        repo.set_repo("repo-1".to_owned());
        assert!(repo.reaches("installation-1", "repo-1", ""));
        assert!(repo.reaches("installation-1", "repo-1", "chat"));
        assert!(!repo.reaches("installation-2", "repo-2", ""));
    }

    #[test]
    fn a_ci_ledger_reaches_its_repositorys_installations() {
        let ledger = Outbox::new("ci_ledger:repo-1".to_owned());
        assert!(!ledger.reaches("installation-1", "repo-1", ""));
        ledger.set_repo("repo-1".to_owned());
        assert!(ledger.reaches("installation-1", "repo-1", ""));
        assert!(ledger.reaches("installation-1", "repo-1", "tartan"));
        assert!(!ledger.reaches("installation-2", "repo-2", ""));
    }

    #[test]
    fn a_ci_ledger_gives_a_project_only_its_own_runs() {
        let ledger = Outbox::new("ci_ledger:repo-1".to_owned());
        let web = serde_json::json!({"run": {"project_name": "web"}});
        let check = serde_json::json!({"project_name": "web"});
        let nameless = serde_json::json!({"attempt_id": "a"});
        assert!(
            ledger.concerns(&web, "api"),
            "unscoped sources reach every project"
        );
        ledger.set_event_project(&["/run/project_name", "/project_name"]);
        assert!(ledger.concerns(&web, "web"));
        assert!(!ledger.concerns(&web, "api"));
        assert!(!ledger.concerns(&check, "api"));
        assert!(
            ledger.concerns(&web, ""),
            "the repository's installations see every run"
        );
        assert!(ledger.concerns(&nameless, "api"));
    }

    #[test]
    fn an_installation_reaches_its_own_project_only() {
        let issues = Outbox::new("extension:issues-chat".to_owned());
        issues.set_repo("repo-1".to_owned());
        issues.set_project("chat".to_owned());
        assert!(issues.reaches("kanban-chat", "repo-1", "chat"));
        assert!(!issues.reaches("kanban-web", "repo-1", "web"));
        assert!(!issues.reaches("kanban-repo", "repo-1", ""));
        assert!(!issues.reaches("issues-chat", "repo-1", "chat"));

        let repository = Outbox::new("extension:issues-repo".to_owned());
        repository.set_repo("repo-1".to_owned());
        assert!(repository.reaches("kanban-repo", "repo-1", ""));
        assert!(!repository.reaches("kanban-chat", "repo-1", "chat"));
    }
}
