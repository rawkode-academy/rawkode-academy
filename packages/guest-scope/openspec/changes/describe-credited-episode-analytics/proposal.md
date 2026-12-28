## Why

The MCP service, website and collaboration graph bundle shared TypeScript directly. Identity and organisation checks remain with callers. A mismatch here can disclose an unrelated episode's metrics or double count a partner's results.

## What Changes

Record the current behaviour of `packages/guest-scope` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`credited-episode-analytics`](specs/credited-episode-analytics/spec.md) — Select the videos associated with a credited person and compute collaborator totals from a supplied analytics snapshot.

## Impact

Documentation only. No runtime or deployment changes.
