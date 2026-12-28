## Why

An existing WebP suppresses a scheduled run even if catalogue facts change. Editors need to know when a forced render is required and why a video is skipped before any rendering occurs.

## What Changes

Record the current behaviour of `rawkode-academy-platform-video-thumbnails` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`catalogue-thumbnails`](specs/catalogue-thumbnails/spec.md) — Fill gaps in the video artwork bucket while limiting the AI and browser work started per hourly sweep.

## Impact

Documentation only. No runtime or deployment changes.
