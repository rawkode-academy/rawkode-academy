## Context

Source snapshot for `packages/guest-scope` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Join credits to a supplied handle

The query requests casting credits and course authors alongside video IDs. GUEST contributes guests. HOST, CO_HOST and AUTHOR contribute hosts. Course authors extend host eligibility only for their lesson video IDs. The normaliser trims, lowercases and collapses non-alphanumerics to hyphens. A nonempty normalised handle can match an exact person ID or normalised GitHub handle. Returned episodes include the role without the cast arrays.

### Map only supported video identifiers

A stored 11-character YouTube ID matching the supported alphabet takes precedence. Otherwise a nonempty normalised title must be unique in both input catalogues and the candidate ID valid and unclaimed by an explicit mapping. The catalogue and daily SQL use the latest fetch by video or video and day. Daily SQL interpolates values. Callers must validate IDs and dates before construction and own Basin permissions.

### Aggregate an already authorised list

The partner function receives video IDs and a snapshot, combines watch-slug and optional lesson counts, then joins optional YouTube views and minutes for the 90-day and lifetime periods. It orders by combined lifetime view count. It performs no storage, membership lookup, date filtering or logging. The website resolves partner memberships separately.

## Operational limits and recovery

Unmatched titles can omit YouTube data while leaving site views usable. A repeated input ID adds its figures again, so callers need a unique list. A stale snapshot retains its generation timestamp. Diagnose missing metrics by checking credits, course membership, ID mapping and snapshot generation separately.

## Evidence

- [`index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/guest-scope/index.ts)
- [`partner.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/packages/guest-scope/partner.ts)
- [`/projects/rawkode.academy/website/src/lib/analytics/guest.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/analytics/guest.ts)
- [`/projects/rawkode.academy/website/src/lib/analytics/partner.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/analytics/partner.ts)
- [`/projects/rawkode.academy/website/src/lib/analytics/snapshot.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/analytics/snapshot.ts)
- [`/projects/rawkode.academy/website/src/tests/analytics-guest.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/analytics-guest.test.ts)
- [`/projects/rawkode.tools/mcp/src/guest.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.tools/mcp/src/guest.ts)
- [`/projects/rawkode.academy/platform/video-collaborations/read-model/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-collaborations/read-model/schema.ts)
