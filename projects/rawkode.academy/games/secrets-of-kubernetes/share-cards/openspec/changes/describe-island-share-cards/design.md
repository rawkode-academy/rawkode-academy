## Context

Source snapshot for `projects/rawkode.academy/games/secrets-of-kubernetes/share-cards` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The site and Worker have different entry points

The site checks the session and payload before forwarding to `POST /generate` on `SKI_SHARE_CARDS`. The Worker also exposes `generateCard` by RPC. Its handler has no session check of its own. The generator enables the HTTP mode and a Workers development address. Neither the SVG nor share text includes the supplied person name or ID.

### One stored image per generation

The Worker uses a new CUID2 and writes the SVG to `UGC_BUCKET` under `games/ski/share-cards/<id>.svg` with SVG metadata. The response includes `cardId`, the site's `imageUrl`, `shareText` and a `shareUrl` pointing to the game. There is no D1 record.

## Operational limits and recovery

The Worker maps thrown JSON and generation errors alike to HTTP 400. Check the generated Worker logs and traces and R2 availability before retrying. Another successful call creates another ID. The site logs transport failures and adds `immutable` to its public one-year image cache policy. A cached copy can outlive the object. The health response does not read the bucket.

## Evidence

- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards/http/http-service.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards/service.cue)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/share-card/generate.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/share-card/generate.ts)
- [`/projects/rawkode.academy/website/src/pages/api/games/ski/share-card/[cardId].svg.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/pages/api/games/ski/share-card/%5BcardId%5D.svg.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/games/secrets-of-kubernetes/share-cards/env.cue)
