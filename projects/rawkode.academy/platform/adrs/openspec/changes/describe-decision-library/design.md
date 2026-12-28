## Context

Source snapshot for `projects/rawkode.academy/platform/adrs` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Resolve the decision and its byline separately

The `ADRS` GraphQL binding resolves `Adr` by its public slug, including the decision number. The row holds title, adoption date in milliseconds, JSON document and an optional update time. The author table keys a decision and person, with an explicit position. Only person IDs cross to the people subgraph. There is no authoring operation or viewer check in the reader.

### Collect sibling lookups within the request

The batch loader groups keys using the GraphQL context, caches promises per context and chunks ID lists at 90. One failed load rejects the queued lookups. A new request gets a fresh state even when the schema is reused.

## Operational limits and recovery

A missing author association produces an empty collection. For a failed byline, use the generated service traces to check the association query before the people lookup. Query the affected ID in a new request after correcting upstream data. The batching tests count queries within the fixture size.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/adrs/read-model/schema.ts)
- [`read-model/batch.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/adrs/read-model/batch.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/adrs/data-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/adrs/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/adrs/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`/docs/decisions/README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/docs/decisions/README.md)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/adrs/env.cue)
