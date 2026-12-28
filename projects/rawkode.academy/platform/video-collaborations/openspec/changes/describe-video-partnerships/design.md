## Context

Source snapshot for `projects/rawkode.academy/platform/video-collaborations` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Limit each request to current associations

The `VIDEO_COLLABORATIONS` Worker reads collaborator profiles and D1 video links. A request-scoped promise supplies both directions from one ordered join. The profile and full collaborator list remain queryable independently of the dates on a link. The tracked call-to-action value is not part of the public credit.

### Use gateway roles and memberships

The generated context forwards the user, roles and organisations. `mayViewAnalytics` permits `collab_admin` or membership of the collaborator's non-null identity organisation. The resolver reads a KV snapshot and calls the shared partner helper with active video IDs. It combines watch and lesson views, omits unmatched Academy records and lets per-video YouTube totals remain null.

## Operational limits and recovery

Analytics can be null for lack of access or a missing snapshot. Check caller scope and snapshot generation time before diagnosing missing totals in the Worker traces. A rejected announcement produces a GraphQL error before the D1 update. Read the profile again after an uncertain mutation. The analytics binding supplies aggregates and does not verify the live video data on demand.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-collaborations/data-model/schema.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-collaborations/read-model/schema.ts)
- [`tests/read-model.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-collaborations/tests/read-model.test.ts)
- [`tests/analytics.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-collaborations/tests/analytics.test.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-collaborations/service.cue)
- [`/packages/guest-scope/partner.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/packages/guest-scope/partner.ts)
- [`/projects/rawkode.academy/api/src/transport/service-binding.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/api/src/transport/service-binding.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/video-collaborations/env.cue)
