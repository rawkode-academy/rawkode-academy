## Context

Source snapshot for `projects/rawkode.academy/platform/supporters` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The active window belongs to the query

The `SUPPORTERS` binding exposes name, website, optional logo and references to seasons and technologies. The list and reverse fields evaluate dates against the Worker clock. Direct `Supporter` entity resolution uses only its D1 ID. Activity filtering therefore cannot be used to keep historical metadata private. There is no write interface in this subgraph.

### Season and technology assignments have different cardinality

The two link tables cascade on local supporter deletion. A technology ID has a unique index across supporters. A season can have several supporters. Both link lists on the supporter sort by target ID. A site-wide supporter may have neither link.

## Operational limits and recovery

An expired row can still occupy the technology's unique slot. Inspect the stored association and both dates before correcting an assignment outside this reader. Use the generated traces and compare the direct entity with the filtered fields to distinguish expiry from an absent row.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/supporters/read-model/schema.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/supporters/data-model/schema.ts)
- [`data-model/migrations/0000_mushy_maggott.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/supporters/data-model/migrations/0000_mushy_maggott.sql)
- [`data-model/migrations/0002_add_supporter_seasons.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/supporters/data-model/migrations/0002_add_supporter_seasons.sql)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/supporters/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/supporters/env.cue)
