## Context

Source snapshot for `projects/rawkode.academy/platform/show-seasons` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### A season owns its schedule

The `SHOW_SEASONS` Worker reads D1 through Drizzle. Season number is unique within a show, and episode number within a season. The local foreign key cascades from season to scheduled episodes. The show itself is identified by a string across databases. This subgraph resolves `ShowSeason` by ID without requiring a video or an episode code.

## Operational limits and recovery

The read Worker has no mutation, date filter or per-viewer entitlement check. Treat returned URLs as published schedule data. Missing links are normal. For absent slots compare season IDs and the two uniqueness constraints, then inspect the generated traces for D1 errors. Deleting a season removes its local episode rows and requires a separate data restoration to undo.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/show-seasons/data-model/schema.ts)
- [`data-model/migrations/0000_create_show_seasons.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/show-seasons/data-model/migrations/0000_create_show_seasons.sql)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/show-seasons/read-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/show-seasons/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/show-seasons/env.cue)
