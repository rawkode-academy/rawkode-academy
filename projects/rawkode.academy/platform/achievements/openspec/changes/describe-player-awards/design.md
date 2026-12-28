## Context

Source snapshot for `projects/rawkode.academy/platform/achievements` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Clients choose award criteria

The CNIcon score handler reads the current week's leaderboard entry (returning early if present), records the score, reads the previous week's rank, calls `recordWeeklyStats`, evaluates achievements in the site and calls `unlockAchievements`. The write Worker accepts person, namespace and award IDs from the RPC caller. Its fetch handler replies `ok`. The federated read fields filter by supplied namespace and person ID. Those selectors alone establish no caller identity.

### Two D1 keys serve different lifetimes

Drizzle stores each award and timestamp under a three-part key. Each player and namespace also has one JSON stats document plus update time. `playerStats` exposes distinct logo count as `correctCount`. The stored names remain inside the aggregate. The generated Workers share the DB binding and emit logs and traces.

## Operational limits and recovery

A bulk unlock inserts one ID at a time. Repeating it after a failure reports only remaining inserts. Weekly totals use a read followed by an upsert. The last week and last credited week guard adjacent repeats only. Concurrent changes can be lost and an older week can count again. Inspect both GraphQL fields before reconstructing a partial submission.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/achievements/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/achievements/read-model/schema.ts)
- [`write-model/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/achievements/write-model/main.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/achievements/service.cue)
- [`/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts)
- [`/projects/rawkode.academy/website/src/lib/games/guess-the-logo-achievements.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/lib/games/guess-the-logo-achievements.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/achievements/env.cue)
