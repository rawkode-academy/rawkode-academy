## Why

A path is permanent today, so a group or repository with the wrong name, or in the wrong group, stays there. The forge's owner wants to restructure at will: rename groups, rename repositories and move either, as a button and not as configuration.

## What Changes

- Forge owners rename and move groups and repositories on their Settings tab. Deleting moves to the same tab.
- A node keeps its id and everything that hangs on it. Its path, and the paths below it, change.
- Tokens, placements, notifications, extensions' paths and open-issue counts follow.
- **BREAKING**: `ci.allowed_repos` takes repository ids or `*`, no longer paths, so that no configuration names a path that can change.
- Not included: redirects from old addresses. The old address of every move is recorded, so they can be added.

## Capabilities

### New Capabilities

None.

### Modified Capabilities

- `forge-hierarchy`: nodes can be renamed and moved.
- `access-tokens`: a token's repository list follows what moves.

## Impact

`crates/tartan-forge` (forge, group, repository, CI ledger, inbox and identity actors), the gateway's `/-/api/moves`, the web's settings pages, `ci.allowed_repos` in the deployment's configuration, and the documentation. The change adds tables and alters none, so a forge starts on its existing data.
