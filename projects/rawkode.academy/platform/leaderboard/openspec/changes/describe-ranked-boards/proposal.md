## Why

The same score service supports a best score and a first attempt. Read-side ordering matters to any game that considers a smaller value better.

## What Changes

Record the current behaviour of `rawkode-academy-platform-leaderboard` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`ranked-boards`](specs/ranked-boards/spec.md) — Record a score within a game's named board and expose competition ranks to GraphQL clients.

## Impact

Documentation only. No runtime or deployment changes.
