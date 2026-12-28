## Context

Source snapshot for `projects/rawkode.academy/platform/news` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The story ID is the URL slug

The `NEWS` subgraph returns the D1 title, description, rich-text body and publication and optional edit instants. The query does not check a viewer identity or apply a time embargo. The separate rawkode.news application is outside this data model.

### Expand references in batches

Author and technology associations have separate positions and composite keys. The loader fetches links in groups of up to 90 story IDs, assembles ordered ID arrays and reuses results within the request. Reverse lookups load linked stories once, then partition them by owner.

## Operational limits and recovery

Unlinked stories have empty reference arrays. A missing author profile can affect the gateway independently of the story query. Use the generated logs and traces to compare the direct ID lookup and the selection through the related entity. A failed request can be repeated with a fresh loader context.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/news/read-model/schema.ts)
- [`read-model/batch.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/news/read-model/batch.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/news/data-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/news/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/news/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/news/env.cue)
