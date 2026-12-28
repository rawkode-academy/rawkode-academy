## Why

A browser can subscribe to more than one event. Queue redelivery must distinguish a notification that already succeeded, a failed attempt and an endpoint the push service has retired.

## What Changes

Record the current behaviour of `rawkode-academy-platform-notifications` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`stream-push`](specs/stream-push/spec.md) — Register a browser's interest in a subject and send Web Push notifications when Studio announces a live stream.

## Impact

Documentation only. No runtime or deployment changes.
