## Context

Source snapshot for `projects/rawkode.academy/platform/leaderboard` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The game owns submission policy

The website checks the player and challenge before using `LEADERBOARD_WRITE` with `onlyIfAbsent` for a weekly board. `recordScore` trusts the binding caller's namespace, person ID, optional display name and score type. The write Worker's HTTP response is a static `ok`. The read schema accepts board and person selectors without enforcing a session in the resolver.

### Scoring direction is per write

D1 stores a generated ID, board keys, person details, score and date. The RPC computes rank by counting strictly better scores in the caller's chosen direction. The GraphQL projection always ranks larger values first. There is no persisted direction field.

## Operational limits and recovery

The person index has no uniqueness constraint and selection precedes insertion. Overlapping first attempts can create more than one entry. For discrepancies, compare `leaderboardEntry` with the full list for the same board and inspect generated Worker invocation logs and traces. Retrying `onlyIfAbsent` preserves an existing sequential result but does not resolve duplicate rows.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/leaderboard/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/leaderboard/read-model/schema.ts)
- [`write-model/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/leaderboard/write-model/main.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/leaderboard/service.cue)
- [`/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/leaderboard/env.cue)
