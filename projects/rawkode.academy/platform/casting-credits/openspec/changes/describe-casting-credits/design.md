## Context

Source snapshot for `projects/rawkode.academy/platform/casting-credits` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Type, ID, person and role form the key

D1 stores a position in addition to the four-part primary key. The federated `CASTING_CREDITS` reader maps `HOST`, `CO_HOST`, `GUEST` and `AUTHOR` to stored roles. It supplies a Person reference, subject type, subject ID, position and role. Display names require the people subgraph.

### Episode support has a narrower surface

The subject enum and person filter accept `EPISODE`. Only Video, Show and Course receive subject-side fields in this schema. There is no publication check or write operation here. A caller that needs visibility rules must apply them outside this association query.

## Operational limits and recovery

An unknown person or subject returns an empty list. For a credit with missing person details, check the Person reference separately in the gateway trace. A repeated four-part key conflicts in D1. Correct the specific association at the data source and compare both read directions.

## Evidence

- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/casting-credits/read-model/schema.ts)
- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/casting-credits/data-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/casting-credits/tests/read-model.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/casting-credits/service.cue)
- [`/projects/rawkode.academy/api/wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/wrangler.jsonc)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/casting-credits/env.cue)
