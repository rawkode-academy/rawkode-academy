## Context

Source snapshot for `projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Two collections share a vocabulary

The game constants supply separate insult and comeback IDs. `SkiPlayerLearnedPhrases` exposes both catalogues and stores a learned timestamp per person and ID in two D1 tables. The RPC returns ID arrays, leaving display text with the game. The website authenticates the player and passes the session ID over `SKI_PLAYER_LEARNED_PHRASES`. The Worker fetch handler only answers `/health` successfully.

## Operational limits and recovery

Initialisation inserts each selection separately, without conflict handling. If interrupted after an insult insert, the next call returns what is present and can leave the comeback collection empty. Inspect both arrays with `getPlayerPhrases` before retrying individual lessons. A thrown write reaches the website's logged 500 response. The generated logs and traces cover invocation, while the probe reads neither table.

## Evidence

- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases/http/http-service.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases/data-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases/service.cue)
- [`/projects/rawkode.academy/games/secrets-of-kubernetes/constants/insults.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/constants/insults.ts)
- [`/projects/rawkode.academy/games/secrets-of-kubernetes/constants/types.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/constants/types.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/learn-phrase.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/learn-phrase.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/player/init.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/player/init.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases/env.cue)
