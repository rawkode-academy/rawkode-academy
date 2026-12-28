## Context

Source snapshot for `projects/rawkode.academy/platform/transcription-terms` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Type is part of the lookup

The `TRANSCRIPTION_TERMS` subgraph extends Video, Show, Person, Technology and Episode. It converts the ID to a string and selects by entity kind and foreign ID. The D1 key adds the term itself. Legacy rows default to technology. There is no writer, per-viewer filter or dependency on an AI service in this subgraph.

## Operational limits and recovery

Order follows SQLite row IDs. Reinsertion can change order even for the same spelling. Diagnose missing hints by selecting `terms` on the specific entity and checking its ID and kind. Review the query trace before investigating the downstream workflow, which also normalises and deduplicates phrases.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcription-terms/read-model/schema.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcription-terms/data-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcription-terms/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcription-terms/service.cue)
- [`/projects/rawkode.academy/platform/transcriptions/src/workflow.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/workflow.ts)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcription-terms/env.cue)
