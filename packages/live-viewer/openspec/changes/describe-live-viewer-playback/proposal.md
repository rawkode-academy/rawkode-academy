## Why

The website and Arcade can replace a stream while a request, peer or cleanup is still pending. State notifications have to belong to the current attempt. A successful SDP exchange alone does not mean the viewer has a frame.

## What Changes

Record the current behaviour of `packages/live-viewer` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`live-viewer-playback`](specs/live-viewer-playback/spec.md) — Coordinate browser live-state refresh and receive-only WHEP playback across replacements, retries and unmounts.

## Impact

Documentation only. No runtime or deployment changes.
