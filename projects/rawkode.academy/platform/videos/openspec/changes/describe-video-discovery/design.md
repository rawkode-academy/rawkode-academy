## Context

Source snapshot for `projects/rawkode.academy/platform/videos` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### The ID anchors the recording

The `VIDEOS` binding resolves a D1 row by ID, including title, subtitle, optional rich-text description alongside Markdown, duration, audio size, resources and optional RealtimeKit metadata. It constructs stream and thumbnail URLs from the ID. The reader does not probe media storage. Chapters, guests and channel mappings live behind separate bindings.

### Selection rules vary by query

The schema treats `courseOnly` as a listing rule. Unfiltered ID lookup, entity resolution and explicit lesson inclusion do not require a viewer role here. `getVideoVersions` lists ID and nullable update time for ordinary catalogue rows, including future broadcasts, by ID. An edit in a related subgraph need not change this timestamp.

## Operational limits and recovery

The query resolves unavailable resources to an empty list and an unconverted rich description to null. If a video appears missing, compare ID lookup, the course flag and the publication instant before treating it as a database failure. Consult generated Worker traces for GraphQL errors and the content service for missing files.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/videos/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/videos/read-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/videos/tests/read-model.test.ts)
- [`tests/rich-text.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/videos/tests/rich-text.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/videos/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/videos/env.cue)
