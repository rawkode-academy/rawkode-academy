## Why

A reader can find a video through a feed, search result or scheduled watch page. Those paths apply different time filters. The distinction between live data and a prerendered route also determines when a correction becomes visible.

## What Changes

Record the current behaviour of `rawkode-academy-website` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`academy-publication`](specs/academy-publication/spec.md) — Publish the Academy's articles, courses, watch pages and discovery surfaces from a mix of repository files and gateway collections.
- [`academy-content-freshness`](specs/academy-content-freshness/spec.md) — Manage shared cache safety, graceful degradation and recovery after content writes.
- [`academy-viewer-sessions`](specs/academy-viewer-sessions/spec.md) — Identify a returning browser or mobile player and bind saved positions and game results to that account.
- [`academy-live-and-insights`](specs/academy-live-and-insights/spec.md) — Report confirmed Studio playback and collect bounded audience events for scheduled aggregate reporting.
- [`academy-enquiries-and-signups`](specs/academy-enquiries-and-signups/spec.md) — Route funding enquiries and learner opt-ins to their respective delivery systems without conflating the outcomes.
- [`academy-browser-lessons`](specs/academy-browser-lessons/spec.md) — Run the two embedded PKCE course examples in a browser WebContainer from bundled demo files.

## Impact

Documentation only. No runtime or deployment changes.
