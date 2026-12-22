## MODIFIED Requirements

### Requirement: Subscriptions are scoped to the installation
An installation SHALL receive the events matching its manifest's `subscribe` patterns from its repository and from the extensions installed beside it: on the repository for an installation of the repository, on the same project for one on a project. An installation SHALL never receive its own events.

#### Scenario: Another repository
- **WHEN** a ref is updated in `acme/other`
- **THEN** an installation on `acme/api` does not receive it

#### Scenario: Another extension on the repository
- **WHEN** Issues on `acme/api` emits `x.issues.tartan.rawkode.academy.issue.created`
- **THEN** Kanban on `acme/api`, subscribed to it, receives it

#### Scenario: Another project
- **WHEN** Issues on project `site` emits an event
- **THEN** Kanban on project `api` of the same repository does not receive it

### Requirement: Each event reaches on-event once
An installation SHALL store events in its inbox with its place in the source's log in one transaction, and SHALL hand them to `on-event` in order per source. What `on-event` stores for an event SHALL be kept once, in the transaction that takes the event out of the inbox. An event `on-event` fails on (an error, a trap or an exhausted limit) SHALL be kept as a dead letter and SHALL NOT block the events after it.

#### Scenario: Failing event
- **WHEN** `on-event` fails on one event of three
- **THEN** the other two are processed and the failing one is a dead letter

#### Scenario: The actor stops
- **WHEN** an installation's actor stops after it was told of an event, fetched it, stored it, handled it or committed it
- **THEN** it wakes by itself and the event is handled exactly once

## ADDED Requirements

### Requirement: An event can be put off
An event `on-event` answers `unavailable` to SHALL be tried again with a growing delay, holding back only later events of its source, and SHALL become a dead letter after a day.

#### Scenario: Put off once
- **WHEN** `on-event` answers `unavailable` to an event and accepts it on the next attempt
- **THEN** the event is handled once, before the later events of its source

### Requirement: History is asked for
An installation SHALL receive the events recorded since it was installed. For a pattern with `history: true` it SHALL also receive the matching events its sources recorded before.

#### Scenario: Kanban after Issues
- **WHEN** Kanban, whose pattern asks for history, is installed on a repository whose Issues already emitted issue snapshots
- **THEN** it receives those snapshots promptly

#### Scenario: Without history
- **WHEN** an extension whose pattern does not ask for history is installed
- **THEN** it receives only what is recorded from then on
