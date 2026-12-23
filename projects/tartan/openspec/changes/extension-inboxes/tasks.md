## 1. Plan

- [x] 1.1 Store versions, settings and registered events with the repository, in one transaction for all projects
- [x] 1.2 Name the plan's revision in every call; ask for the entry when behind
- [x] 1.3 `settings.changed`; Mirrors acts on it

## 2. Inboxes

- [x] 2.1 Look up who registered for an event, and tell only those
- [x] 2.2 Fetch events into an inbox; handle them in order, each in one transaction
- [x] 2.3 Keep going after a crash at any step
- [x] 2.4 `history` in manifests; Kanban, Cuenv Build, Reviews, Releases, Pull requests and Delivery ask for it

## 3. Checks

- [x] 3.1 100 projects cost a push as many statements as 10
- [ ] 3.2 Measure a cold start and a push on the deployed forge
