## Why

An exact person ID can collide with a different person's normalised GitHub handle. Which profile wins determines both direct lookups and the member view.

## What Changes

Record the current behaviour of `rawkode-academy-platform-people` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`people-directory`](specs/people-directory/spec.md) — Resolve Academy people by ID or GitHub username and supply the profile behind the signed-in member's page.

## Impact

Documentation only. No runtime or deployment changes.
