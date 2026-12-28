## Why

A player can submit a week once, receive competition credit for a different week later, and unlock the same named award in another game. These operations use different duplicate checks.

## What Changes

Record the current behaviour of `rawkode-academy-platform-achievements` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`player-awards`](specs/player-awards/spec.md) — Keep each game's awards and weekly performance separate while letting clients read a player's progress.

## Impact

Documentation only. No runtime or deployment changes.
