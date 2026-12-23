//! What a repository, the sources of its events and its extensions say to each other.
//!
//! The repository actor holds the plan: which extensions run on it and on each of its projects,
//! their versions, their settings and the events they registered for. A push writes it in one
//! transaction and calls no extension. A call or a notice carries a [`PlanRef`], so an extension
//! actor that has seen an older revision asks for its [`PlanEntry`] before it goes on.
//!
//! An actor that records events asks the repository [`WhoWants`] them and sends each of those a
//! [`Notify`]. The extension actor then fetches them with [`PullEvents`] into its own inbox.

use rivetkit::prelude::Action;
use serde::{Deserialize, Serialize};

use crate::{Envelope, EventPattern, InstallationSpec};

/// The type of the event a push records when it changed the version or settings of installations.
/// It goes only to those of them that registered for it, which its data names in `installations`.
pub(crate) const SETTINGS_CHANGED: &str = "settings.changed";

/// The revision of a repository's plan that a call or notice was made with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanRef {
    /// The repository.
    pub repo_id: String,
    /// The revision in which the installation last changed. An installation that has seen a
    /// newer one keeps it.
    pub revision: i64,
}

/// A type of event an installation receives.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    /// The event types.
    pub event: EventPattern,
    /// Whether it also receives those recorded before it registered.
    #[serde(default)]
    pub history: bool,
    /// When it registered, in milliseconds.
    #[serde(default)]
    pub listed_at: i64,
}

impl Registration {
    /// Whether an event of type `kind` recorded at `at_ms` goes to the installation.
    pub(crate) fn wants(&self, kind: &str, at_ms: i64) -> bool {
        (self.history || at_ms > self.listed_at) && self.event.matches(kind)
    }
}

/// Whether `event` goes to `installation_id`, which registered for `registrations`. The scope of
/// the event (its project) is the source's to check.
pub(crate) fn wants(
    registrations: &[Registration],
    installation_id: &str,
    event: &Envelope,
) -> bool {
    if event.kind == SETTINGS_CHANGED
        && !event.data["installations"]
            .as_array()
            .is_some_and(|named| named.iter().any(|id| id == installation_id))
    {
        return false;
    }
    registrations
        .iter()
        .any(|registration| registration.wants(&event.kind, event.at_ms))
}

/// An installation as the repository's plan has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanEntry {
    /// The revision in which it last changed.
    pub revision: i64,
    /// What it runs, where, and with which settings.
    pub spec: InstallationSpec,
    /// The events it registered for.
    pub registrations: Vec<Registration>,
    /// The sources of its events, when it registered for their history: it fetches that from each
    /// of them once it is installed.
    #[serde(default)]
    pub sources: Vec<String>,
}

/// Asks the repository for an installation's entry in the plan; `None` when it is not installed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlanQuery {
    /// The installation.
    pub installation_id: String,
}

impl Action for PlanQuery {
    type Output = Option<PlanEntry>;

    const NAME: &'static str = "planEntry";
}

/// A type of event a source recorded, and the project it concerns.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RecordedKind {
    /// The event type.
    pub kind: String,
    /// The project the events' data names, for a source whose events each concern one, like the
    /// CI ledger. `None`: every project.
    #[serde(default)]
    pub project: Option<String>,
}

/// Asks the repository who registered for events that `source` recorded. The answer may hold an
/// installation that no single event goes to; [`PullEvents`] decides for each event.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WhoWants {
    /// The source, as in [`Envelope::source`]. An extension never receives its own events.
    pub source: String,
    /// The project of the extension the source is, `""` for one of the repository's own: its
    /// events reach only the others there. `None` when the source is not an extension.
    #[serde(default)]
    pub project: Option<String>,
    /// What it recorded.
    pub kinds: Vec<RecordedKind>,
    /// Asks for everyone registered for any event at all.
    #[serde(default)]
    pub everyone: bool,
}

impl Action for WhoWants {
    type Output = Vec<Subscriber>;

    const NAME: &'static str = "whoWants";
}

/// An installation that registered for events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscriber {
    /// The installation.
    pub installation_id: String,
    /// The pool its actor runs in. The actor may not exist yet: get or create it.
    pub pool: Option<String>,
    /// The plan it was found in.
    pub plan: PlanRef,
}

/// Tells an installation that `source` has events for it up to `through`. Answered once the
/// installation has stored that; it fetches the events afterwards.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notify {
    /// The source.
    pub source: String,
    /// The newest event the installation was found for.
    pub through: u64,
    /// The plan it was found in.
    pub plan: PlanRef,
    /// The last event the source sent it before installations had inboxes; 0 when none.
    #[serde(default)]
    pub delivered: u64,
}

impl Action for Notify {
    type Output = ();

    const NAME: &'static str = "notify";
}

/// Fetches the events of a source that go to an installation, in order.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PullEvents {
    /// The installation.
    pub installation_id: String,
    /// Its project, `""` for the repository's own.
    pub project: String,
    /// The events it registered for.
    pub registrations: Vec<Registration>,
    /// The last event it has seen.
    pub after: u64,
    /// The last event to return, or `None` to learn only where the log ends.
    pub through: Option<u64>,
}

impl Action for PullEvents {
    type Output = Pulled;

    const NAME: &'static str = "pullEvents";
}

/// A page of [`PullEvents`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pulled {
    /// The events that go to the installation.
    pub events: Vec<Envelope>,
    /// The last event the source looked at, `through` when it reached it. For a pull without
    /// `through`, the end of the log.
    pub scanned: u64,
}
