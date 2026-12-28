## Why

Queue acknowledgement signals that the job was accepted. Ingest needs a separate way to tell a running job, an interrupted container and a completed transcode apart.

## What Changes

Record the current behaviour of `rawkode-academy-platform-video-processing` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`media-job-control`](specs/media-job-control/spec.md) — Start, supervise and inspect a single audio extraction or recording transcode from a queue or Worker binding.
- [`recording-renditions`](specs/recording-renditions/spec.md) — Produce audio, originals and adaptive streams from bucket objects, preserving Studio attribution.

## Impact

Documentation only. No runtime or deployment changes.
