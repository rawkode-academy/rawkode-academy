## Why

The current application uses Astro pages, server actions and Drizzle-backed domains. The project guide's earlier React Router and test framework notes do not describe the current route tree or the Bun tests for source ingestion and URL matching.

## What Changes

Record the current behaviour of `rawkode-news` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`community-posts`](specs/community-posts/spec.md) — Publish tagged links and discussions through Rawkode News, with distinct browser and machine-readable representations.
- [`news-source-review`](specs/news-source-review/spec.md) — Collect RSS, Atom and Bluesky links into a review queue while keeping discovery separate from publication.

## Impact

Documentation only. No runtime or deployment changes.
