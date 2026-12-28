## Why

The site records the result before updating the other game services. A downstream error can leave a valid new total behind even though the screen reports failure.

## What Changes

Record the current behaviour of `rawkode-academy-game-sok-player-stats` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`island-player-stats`](specs/island-player-stats/spec.md) — Carry a player's game totals, personal bests and rank from one battle to the next.

## Impact

Documentation only. No runtime or deployment changes.
