## Context

Source snapshot for `projects/rawkode.academy/games/secrets-of-kubernetes/achievements` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The website assembles the evidence

The signed-in game result route takes the person from the session. It passes wins, current streak, phrase counts, the available best time and optional win flags to `SKI_ACHIEVEMENTS`. The RPC methods accept that identity and those figures from the binding caller. The Worker serves `/health` over HTTP and returns 404 for other paths.

### An unlock belongs to one player and one definition

The HTTP-mode Worker uses Drizzle on D1. The composite key of `player_achievements` protects the first stored timestamp. `getPlayerAchievements` returns IDs and ISO dates. The catalogue and criteria live in the Worker, independently of the player's rows.

## Operational limits and recovery

An automatic check reads the existing IDs once, then inserts awards individually. A failed call can leave some rows committed. Re-read the player's awards before retrying. Overlapping checks can report the same new award even though D1 stores one row. The website logs a failed result and returns 500. Worker logs and traces are configured by the service generator. The health response does not query D1.

## Evidence

- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/achievements/http/http-service.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/achievements/data-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/achievements/service.cue)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/achievements/env.cue)
