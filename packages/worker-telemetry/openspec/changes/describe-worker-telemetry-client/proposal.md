## Why

The same scrubbers operate on both sides of the binding. A Worker can ship before the collector is connected. The wrapper controls which diagnostics leave the Worker and which service receives them.

## What Changes

Record the current behaviour of `packages/worker-telemetry` for review. The scenarios describe the source at the revision in [the design](design.md).

## Capabilities

### New Capabilities

- [`worker-telemetry-client`](specs/worker-telemetry-client/spec.md) — Wrap a Cloudflare Worker with opt-in Sentry error and log capture through the bound Academy collector.

## Impact

Documentation only. No runtime or deployment changes.
