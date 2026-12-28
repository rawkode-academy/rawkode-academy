## Context

Source snapshot for `projects/rawkode.academy/platform/technologies` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The profile is stored independently of its artwork

D1 has an ID primary key and a unique name. The read model projects category, licence, aliases, related IDs, uses, learning resources, community, CNCF, matrix and SEO data. The deprecated description and nullable rich-text body can coexist. The `TECHNOLOGIES` binding performs no edit or user check and makes no request to the asset bucket.

## Operational limits and recovery

Variant URLs reflect the recorded flags. They do not prove an object exists. If a logo fails to load, compare its flag, returned path and content service response. Use the generated service traces for a failed profile read. An incomplete rich-text backfill leaves the old description available.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/technologies/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/technologies/read-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/technologies/tests/read-model.test.ts)
- [`tests/rich-text.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/technologies/tests/rich-text.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/technologies/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/technologies/env.cue)
