## Why

Initialising a player and teaching an individual phrase have different duplicate and partial-write behaviour. The player screen needs to handle a partially populated collection.

## What Changes

Record the current behaviour of `rawkode-academy-game-sok-player-learned-phrases` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`island-phrases`](specs/island-phrases/spec.md) — Remember which insults and comebacks the player can use across game sessions.

## Impact

Documentation only. No runtime or deployment changes.
