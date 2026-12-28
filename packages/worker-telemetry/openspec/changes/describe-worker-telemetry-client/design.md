## Context

Source snapshot for `packages/worker-telemetry` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Transport through the configured service

The wrapper passes no SDK configuration when TELEMETRY is absent. Otherwise the SDK's fetch transport delegates to the binding. The apparent DSN supplies the envelope path. Project attribution belongs to binding configuration, release comes from version metadata and environment defaults to production. Default PII, tracing and breadcrumbs are disabled. Console capture defaults to info, warn and error with an explicit level override.

### Reduce sensitive context before transfer

The event hook removes user, server name, tags, extras, modules and breadcrumbs. It retains trace context, reduces requests to method and templated path, and removes frame variables and surrounding source. Log attributes are filtered before release and environment are added. The standalone scrub entrypoint also serves the collector, which constructs its own stored rows.

## Operational limits and recovery

Free-text masking is best effort and bounded. Credentials and personal data should never be placed in diagnostic text. Unrecognised path segments can survive. Truncated messages, absent binding, console filtering and downstream rejection can all produce gaps. This package has no durable retry queue or delivery receipt. The local wrapper probe used a stand-in SDK and did not transmit envelopes.

## Evidence

- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/worker-telemetry/package.json)
- [`src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/worker-telemetry/src/index.ts)
- [`src/scrub.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/worker-telemetry/src/scrub.ts)
- [`src/scrub.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/worker-telemetry/src/scrub.test.ts)
- [`/projects/rawkode.tools/telemetry-collector/src/rows.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.tools/telemetry-collector/src/rows.ts)
- [`/projects/rawkode.tools/star-catcher/src/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.tools/star-catcher/src/index.ts)
