## Why

The README example uses `videoId` and describes a Worker API key. The HTTP handler actually reads `id` and compares the bearer value with a Secrets Store binding. The language supplied to the model does not select the output object name.

## What Changes

Record the current behaviour of `rawkode-academy-platform-transcriptions` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`caption-production`](specs/caption-production/spec.md) — Accept a transcription request and produce raw and reviewed WebVTT captions for a catalogue video.

## Impact

Documentation only. No runtime or deployment changes.
