## Context

Source snapshot for `projects/rawkode.academy/platform/emoji-reactions` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Separate browser checks from service calls

The website action supplies a signed-in identity through `EMOJI_REACTIONS`. The write model validates Better Auth cookies for browser requests and compares the session ID with `personId`. Its internal path trusts the supplied ID. Classification relies on request headers, so the handler alone does not establish service identity. The read model compares the supplied person ID literally.

### D1 defines a duplicate

`ReactToContentWorkflow` inserts content, person, emoji and content timestamp as the composite key, with a separate reaction time. There is no conflict clause. `Video.hasReacted` checks the first three dimensions. Aggregates group by emoji and include all saved timestamps. Legacy ID conversion has separate migration code.

## Operational limits and recovery

Workflow creation replies before persistence. Identical keys can fail the insert. Inspect the workflow and read existing reactions before replaying. A later `reaction.added` analytics fetch can throw and be logged without undoing D1. `identity-continuity.test.ts` explicitly documents intended cases, so its existence does not demonstrate a completed migration.

## Evidence

- [`write-model/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/write-model/main.ts)
- [`write-model/better-auth-client.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/write-model/better-auth-client.ts)
- [`write-model/reactToContent.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/write-model/reactToContent.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/data-model/schema.ts)
- [`data-model/migrate-person-ids.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/data-model/migrate-person-ids.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/read-model/schema.ts)
- [`tests/integration/identity-continuity.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/tests/integration/identity-continuity.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/service.cue)
- [`/projects/rawkode.academy/website/src/actions/reaction.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/website/src/actions/reaction.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/emoji-reactions/env.cue)
