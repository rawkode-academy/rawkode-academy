## Context

Source snapshot for `projects/rawkode.academy/platform/shows` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The read model owns the Show identity

The `SHOWS` binding serves a federated entity keyed by D1 ID. The row stores name, tagline, status, a separate publication flag, game format URL, cover and logo dimensions and alternatives, optional update time and podcast metadata. Hosts and episodes arrive through other subgraphs. The reader does not check a viewer role or expose editing operations.

### Structured values can appear later

The JSON document, podcast and subscription data are separate columns. The deprecated description retains its own Markdown. The resolver returns the stored rich text unchanged. An absent document does not trigger Markdown conversion.

## Operational limits and recovery

Missing media dimensions or timestamps can indicate older rows. Check the nullable migrations and the fixture upgrade tests when diagnosing a sparse record. For query failures inspect the Worker traces behind `SHOWS`. Clients that must hide unpublished rows have to use the returned flag.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/shows/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/shows/read-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/shows/tests/read-model.test.ts)
- [`tests/rich-text.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/shows/tests/rich-text.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/shows/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/shows/env.cue)
