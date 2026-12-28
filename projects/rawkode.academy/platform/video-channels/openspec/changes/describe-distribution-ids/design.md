## Context

Source snapshot for `projects/rawkode.academy/platform/video-channels` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### A mapping has two unique directions

D1 enforces uniqueness on video plus platform and on platform plus external ID. The `VIDEO_CHANNELS` subgraph extends the external Video entity. It does not authenticate with channel providers, resolve media or write the mapping. No viewer-specific checks are applied in these resolvers.

## Operational limits and recovery

An unmapped video is valid. Compare the platform list and reverse lookup when a provider ID points at an unexpected video. A conflicting import has to reconcile the existing assignment outside the GraphQL reader. The local D1 tests exercise both constraints and generated logs and traces cover resolver failures.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-channels/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-channels/read-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-channels/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-channels/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-channels/env.cue)
