## Context

Source snapshot for `projects/rawkode.academy/platform/watch-history` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The identity comes from the calling context

The website action requires a user and uses its `WATCH_HISTORY` binding. The browser path validates filtered Better Auth cookies with Academy Identity and uses the session user's ID. The internal path expects a supplied user ID. The handler classifies requests by header presence. Caller isolation depends on routing and the caller, beyond the CORS response. GraphQL takes explicit user IDs without a local ownership check in these resolvers.

### One row per viewer and video

The write model starts `updateWatchPosition`. Its first step upserts seconds and update time on the D1 composite key. The subgraph exposes `Video.watchPosition`, `getWatchPosition` and `continueWatching`. The latter is ordered by update time descending and defaults to ten rows.

## Operational limits and recovery

`trackAnalytics` attempts a `watch_position.updated` CloudEvent after persistence. A missing analytics binding or thrown fetch logs a warning or error without undoing the position. The code does not inspect the collector's HTTP status. Use the workflow ID and read the saved position before resubmitting. Out-of-order completions can move the viewer backwards.

## Evidence

- [`write-model/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/write-model/main.ts)
- [`write-model/better-auth-client.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/write-model/better-auth-client.ts)
- [`write-model/updateWatchPosition.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/write-model/updateWatchPosition.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/read-model/schema.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/data-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/service.cue)
- [`/projects/rawkode.academy/website/src/actions/watch-history.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/actions/watch-history.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/watch-history/env.cue)
