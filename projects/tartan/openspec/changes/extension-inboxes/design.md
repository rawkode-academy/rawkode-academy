# Design

## Context

- Every statement of an actor's database is a request to the Rivet engine, so the number of statements is what a push or an event costs.
- The engine stalls when one actor commits many small transactions in a row.
- Rivet deletes a scheduled alarm before it runs it.

## Decisions

### The repository keeps the plan, installations ask for it
A plan has a revision. Every call names the newest revision in which its installation changed. An installation that has not seen that revision asks the repository for its entry and applies it before the call. Sending settings along with the revision was rejected: a slow caller could put back older ones.

### One transaction for a push
The root's configuration and every project's are stored together. A half-applied configuration cannot be seen, and there is nothing to resume.

### Sources tell, installations fetch
A source looks up who registered for its new events, notes whom to tell in one row each, and tells them how far its log goes. The installation fetches the events and stores them with its place in one transaction. The source keeps no copy of an event per recipient. No statement reads a whole log: a source looks at 1,000 events at a time. The CI ledger's events are large, so an index of its log holds the type and project of each. A source that delivered events before this change does not look at the old ones: every installation registered for anything goes on from the place it had reached.

### Alarms outlive a stopped actor
An actor sets an alarm before it answers for work it has yet to do, and again when an alarm runs. It drops the alarm only after a few quiet seconds, because setting and dropping are both writes.

### History is asked for
Most extensions react to what happens. Only those that keep a copy need the past, so they say so. Reviews and Releases keep copies of branches and tags, and ask for the history of refs.

## Risks

- A migration that fails is seen on the first use rather than at the push. Only that extension's calls fail, and its data is untouched.
- A new version of an extension that adds `history: true` to a pattern does not fetch history where it is already installed.
