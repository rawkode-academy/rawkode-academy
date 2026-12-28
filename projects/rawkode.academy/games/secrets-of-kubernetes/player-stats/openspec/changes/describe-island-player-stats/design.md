## Context

Source snapshot for `projects/rawkode.academy/games/secrets-of-kubernetes/player-stats` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The caller owns validation

The website requires a session and passes its person ID to `SKI_PLAYER_STATS`. It checks a boolean outcome, finite time above zero and at most 3,600 seconds, and an optional boolean defeat flag. The RPC accepts the supplied inputs. The fetch path offers `/health` and otherwise responds with 404.

### Rank derives from total wins

The D1 row is keyed by person. It contains timestamps, win and loss totals, current and longest streak, elapsed seconds, enemy count and nullable fastest breach. The Worker calculates the rank on read and after writes. Achievement checks and leaderboard fan-out happen in the website.

## Operational limits and recovery

There is no game result ID or transaction across services. The RPC reads the row and writes calculated totals, so a replay can count twice and concurrent writes can overwrite one another. A logged 500 from the website warrants checking the player record and downstream calls before any replay. Generated logs and traces help distinguish a failed stats call from a later failure.

## Evidence

- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/http/http-service.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/data-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/service.cue)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/player/init.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/player/init.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/env.cue)
