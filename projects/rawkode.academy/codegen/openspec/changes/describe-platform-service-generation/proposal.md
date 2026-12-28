## Why

The generator is shared by 35 service declarations. Editing the generated entrypoint instead of the managed source changes what survives the next repository sync.

## What Changes

Record the current behaviour of `projects/rawkode.academy/codegen` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`platform-service-generation`](specs/platform-service-generation/spec.md) — Materialise consistent build inputs, Cloudflare Worker modes and Cuenv tasks from per-service CUE declarations.

## Impact

Documentation only. No runtime or deployment changes.
