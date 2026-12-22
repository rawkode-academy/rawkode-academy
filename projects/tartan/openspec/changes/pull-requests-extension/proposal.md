## Why

Tartan can open a draft pull request but cannot land one, so work still lands through GitHub. Pull requests are product behaviour: states, strategies, who may land what, how it looks. That belongs in an extension, as Issues, Reviews and Builds do. The forge should only supply what an extension cannot do itself, which is to read refs and move a branch safely.

## What Changes

- **A `git` host import.** `resolve`, `is-ancestor` and `update`. An extension's manifest asks for it in `permissions.git` as `read` and `update`.
- **Branch updates run by the forge.** `update` asks for one branch to land on another by rebase, squash or fast-forward, naming the commit expected on each. It is queued with the call's transaction, runs afterwards and answers with a `git.updated` event.
- **A Pull requests extension** (`pulls.tartan.rawkode.academy`): open, edit, ready, draft, close, reopen and merge, as pages, actions and agent tools. It follows pushes, notices a pull request landed by hand and retargets stacked ones.
- **Gates on ref updates.** An extension that lists `ref.update` in `gates` is asked before a push is forwarded and before another extension's branch update runs. Protecting `main` is a setting of Pull requests, not a rule of core's.
- **`diff` with a `base`** shows everything `ref` adds to it: its commits and one diff.

## Follow-ups

This keeps core's drafts working until the extension replaces them:

1. Core's drafts move to the extension with their numbers, the hosted MCP's `open_draft_pull_request` calls it, and core's draft code is deleted. Until then the extension is not installed on the Academy repository, because both would number from 1.

## Impact

- `wit/tartan.wit` (additive), `tartan-extensions` (host import, permission), `tartan-forge` (queue in the extension actor, `BranchUpdater`), `tartan` (`GitBranchUpdater`), the Rust SDK, `web` (`UiDiff`).
- New: `extensions/pulls`.
- The forge keeps a bare copy of each repository it lands branches in, under its state directory. It is a cache and may be deleted.
