## Why

This service has a federated read-model directory that also accepts mutations. Treating it as a read-only projection misses the authority to close a review and initiate publication.

## What Changes

Record the current behaviour of `rawkode-academy-platform-collaboration-reviews` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`review-decisions`](specs/review-decisions/spec.md) — Keep feedback, approvals and a publication request tied to the cut the partner actually reviewed.

## Impact

Documentation only. No runtime or deployment changes.
