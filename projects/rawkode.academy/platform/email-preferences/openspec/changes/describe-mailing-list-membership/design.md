## Context

Source snapshot for `projects/rawkode.academy/platform/email-preferences` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Use the binding as the write surface

The site supplies a prefixed identity through `EMAIL_PREFERENCES`. RPC trusts this caller and exposes `setPreference`, `getPreferences` and `countSubscribers`. Fetch only serves `/health` and 404. D1 stores a composite user, channel and audience key and a separate event table keyed by generated ID. The optional source travels to analytics. It is absent from the event table.

### Check the generated GraphQL boundary separately

The Person fields require `ctx.jwt.payload.sub` equal to the requested ID, filter by channel and audience and sort newest first. Event queries default to 50 with an upper limit of 100. The generated Yoga context provides `userId` from the gateway header. It supplies no JWT object here. An isolated local request with that header reached the guard and returned HTTP 200 with GraphQL errors for both fields.

## Operational limits and recovery

A direct schema probe with synthetic matching JWT context read timestamps and event actions. Selecting an existing preference's exposed `channel` field separately produced a Pothos primary-key resolution error on the composite-key table. These observations concern the local checkout. No deployed GraphQL success is assumed. Membership changes, event inserts and analytics are separate. Inspect current state and history before retrying. An analytics fetch exception is logged and an unsuccessful HTTP status alone is ignored.

## Evidence

- [`data-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/data-model/schema.ts)
- [`data-model/migrations/0000_normal_domino.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/data-model/migrations/0000_normal_domino.sql)
- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/http/http-service.ts)
- [`read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/read-model/schema.ts)
- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/service.cue)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/codegen/platform-service.cue)
- [`/projects/rawkode.academy/website/src/actions/newsletter.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/website/src/actions/newsletter.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-preferences/env.cue)
