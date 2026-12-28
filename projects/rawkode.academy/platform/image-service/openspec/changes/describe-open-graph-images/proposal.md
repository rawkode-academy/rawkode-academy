## Why

The same card can arrive through a share link or a JSON POST. The way these converge on one public cache entry determines when a corrected card becomes visible.

## What Changes

Record the current behaviour of `rawkode-academy-platform-image-service` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`open-graph-images`](specs/open-graph-images/spec.md) — Turn share-card text and an optional image URL into a cacheable PNG or a template preview.

## Impact

Documentation only. No runtime or deployment changes.
