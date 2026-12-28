## Why

The Academy gateway now composes Hive schemas for service bindings. The separate Just recipe still refers to a Cosmo control plane and a different authentication provider. Its launch contract matters to someone trying the older development path.

## What Changes

Record the current behaviour of `projects/rawkode.academy/infrastructure/cosmo` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`local-cosmo-router`](specs/local-cosmo-router/spec.md) — Describe the local container launch recipe for inspecting a Cosmo execution configuration.

## Impact

Documentation only. No runtime or deployment changes.
