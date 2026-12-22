## 1. Forge

- [x] 1.1 `git` in the WIT world, `permissions.git`, the host functions and their checks
- [x] 1.2 Queue, retries and `git.updated` in the extension actor
- [x] 1.3 `GitBranchUpdater`: fast-forward, rebase and squash with leases
- [x] 1.4 SDK: `git` module and `ui::diff_range`

## 2. Extension and web

- [x] 2.1 Pull requests: model, storage, events, tools, actions and pages
- [x] 2.2 `diff` with a `base` shows the range
- [x] 2.3 Documentation

## 3. Replace core's drafts

- [x] 3.1 Extensions are asked before a push is forwarded, and a `main` that only pull requests move
- [x] 3.2 Move the drafts, with their numbers
- [x] 3.3 The hosted MCP opens pull requests through the extension
- [x] 3.4 Delete core's draft routes, actor code and views
- [x] 3.5 Install it on the Academy repository

## 4. Required checks

- [x] 4.1 The ledger compares a branch with `main`
- [x] 4.2 `checks` in the settings, kept from `ci.run.updated`, shown on the page and enforced by `merge`
- [ ] 4.3 Require them on the Academy repository

## 5. Branches of other repositories

- [x] 5.1 `fetch` and `approve` in the host, with `git.fetched` and `git.approved`
- [x] 5.2 The ledger runs approved proposals only, as `untrusted`, and promotes none of their images
- [x] 5.3 `remote`, `update` and `approve` in the extension, its pages and its tools
- [x] 5.4 Use it on the Academy repository
