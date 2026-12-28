## Context

Source snapshot for `projects/rawkode.academy/platform/people` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### One profile anchors the federated graph

The `PEOPLE` service binding resolves `Person` by D1 ID. Pothos exposes names, public handles, derived GitHub avatar and profile URLs and optional social links. `updatedAt` describes the people row alone. Biographies, extra links and credits are independently projected by other subgraphs.

### Member lookup trusts gateway context

`me` reads the forwarded GitHub username from the request. It performs no login and does not derive identity from the person ID argument to another query. This read Worker exposes no profile mutation. Its generated Yoga handler caches the schema for the current environment and reads D1 for each lookup.

## Operational limits and recovery

An unmatched handle returns null. The fallback reads every row with a GitHub handle and takes the first normalised match without a tie order. Check the direct ID before investigating a stale handle. For an unexpected null `me` compare a public username lookup and the gateway's forwarded identity. Generated Worker logs and traces distinguish query errors from absent rows.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/people/read-model/schema.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/people/data-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/people/tests/read-model.test.ts)
- [`tests/TESTING.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/people/tests/TESTING.md)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/people/service.cue)
- [`/projects/rawkode.academy/api/src/transport/service-binding.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/src/transport/service-binding.ts)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/people/env.cue)
