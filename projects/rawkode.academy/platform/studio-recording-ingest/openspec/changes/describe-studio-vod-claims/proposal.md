## Why

An event can be delivered twice, or a Worker can exit after a container starts. The right recovery depends on which of the event, video ownership and job reference already exists.

## What Changes

Record the current behaviour of `rawkode-academy-platform-studio-recording-ingest` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`studio-vod-claims`](specs/studio-vod-claims/spec.md) — Turn an R2 ready marker into one attributable canonical video output and an idempotent transcode request.

## Impact

Documentation only. No runtime or deployment changes.
