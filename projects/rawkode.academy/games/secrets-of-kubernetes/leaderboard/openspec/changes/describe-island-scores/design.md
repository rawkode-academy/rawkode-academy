## Context

Source snapshot for `projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The website chooses the score types

After a win, the signed-in result route submits `fastest_breach` when known and the best streak, total wins and enemies defeated. The binding trusts the supplied person ID and optional name. The list route takes a type and optional limit, while the personal route derives identity from the session. Direct Worker HTTP serves `/health` only.

### D1 stores the best result observed by the caller

`SkiLeaderboard` reads by person and type, then inserts a generated ID or updates the existing row. An improvement keeps the previous name if no new name is supplied. The list returns person, nullable name, position, value and achievement time. The website serializes dates as ISO strings.

## Operational limits and recovery

The person/type index is not unique. Read, write and rank calculation are separate operations, so simultaneous first scores may produce multiple rows. Compare the list with the personal lookup when investigating a discrepancy. The website logs query failures and responds with 500. The generated HTTP Worker enables invocation logs and traces. A healthy probe says nothing about a score write.

## Evidence

- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard/http/http-service.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard/data-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard/service.cue)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/leaderboard.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/leaderboard.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/leaderboard/rank.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/leaderboard/rank.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard/env.cue)
