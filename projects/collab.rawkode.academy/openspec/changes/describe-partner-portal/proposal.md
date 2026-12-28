## Why

The portal switches between staff, partner and read-only views. Knowing which checks happen here and which happen again in the federated API matters when diagnosing access or a missing review.

## What Changes

Record the current behaviour of `rawkode-academy-collab` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`partner-portal`](specs/partner-portal/spec.md) — Let collaborators review cuts, manage their announcement and see Academy and YouTube performance within their organisation.
- [`private-cut-review`](specs/private-cut-review/spec.md) — Upload a new numbered draft and compare what changed without giving the browser bucket credentials.

## Impact

Documentation only. No runtime or deployment changes.
