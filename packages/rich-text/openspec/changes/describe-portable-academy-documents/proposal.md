## Why

Content services, editors and the website need a consistent representation of code, tables, images, diagrams, videos and interactive nodes. The package separates the runtime renderer from the heavier authoring and schema entrypoints.

## What Changes

Record the current behaviour of `packages/rich-text` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`portable-academy-documents`](specs/portable-academy-documents/spec.md) — Convert authoring formats to a shared document tree, check stored documents and render them for HTML, text and Markdown consumers.

## Impact

Documentation only. No runtime or deployment changes.
