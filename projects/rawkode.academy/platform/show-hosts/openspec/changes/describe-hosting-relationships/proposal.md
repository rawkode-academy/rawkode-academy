## Why

The order of credited hosts on a particular show and the order of shows on a profile come from different fields. Resolving either list requires two other subgraphs.

## What Changes

Record the current behaviour of `rawkode-academy-platform-show-hosts` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`hosting-relationships`](specs/hosting-relationships/spec.md) — Let viewers follow a show to its hosts in billing order and a host back to their shows.

## Impact

Documentation only. No runtime or deployment changes.
