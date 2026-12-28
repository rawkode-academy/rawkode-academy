## Context

Source snapshot for `projects/collab.rawkode.academy` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Carry the member identity to the gateway

The old collab hostname redirects permanently to collaborate with path and query. Login stores a PKCE verifier in KV for ten minutes. The callback exchanges the code, reads user information and stores an expiring session behind the portal cookie. Identity roles and organisation membership determine scope. Requests use the member access token. Middleware marks protected responses no-store. Login, callback and health routes are public.

### Narrow the view without replacing the member

The dashboard and analytics pages filter collaborator organisations. The latter shows 90-day and lifetime site views, YouTube views and watch time, linking course-only videos to lessons. An admin can narrow the session to one organisation through `/view-as` and clears that mode with an empty target. The review and announcement handlers reject writes in that mode. Normal requests go to the subgraph for authorisation.

### Sign a single object at a time

Staff request a fifteen-minute PUT for the next MP4 version and its picture fingerprint. Upload goes directly to the private drafts bucket. The delivery handler checks the object by HEAD, then submits its key, size and optional duration and notes to GraphQL. Stored playback is a five-minute signed GET. The player can renew through `/api/cuts/play` with another scoped review lookup. The portal holds separate signing credentials for reads and writes.

### Compare adjacent cuts

The page chooses the requested cut, else current, else last. It compares against the highest earlier version. It lists resolved comments by time and computes duration change where both durations exist. Picture alignment maps seconds across edits and can add sound differences when both audio fingerprints are available. Staff can request a missing picture fingerprint from the browser. Legacy URL-only cuts remain playable without stored-cut comparison.

## Operational limits and recovery

An expired KV session sends the user back through login. Gateway errors can surface as an alert on analytics or a failed action. A valid empty analytics result renders the empty state. View-as starts are logged. Neither a login nor a cut URL is a permanent grant. Signed URLs and access tokens should be kept out of issue reports.

A completed object upload can precede a failed delivery mutation. Check the current draft version and object before retrying. A missing fingerprint limits comparison, while inability to sign a stored cut produces a playback notice. Possession of a signed URL permits that operation until expiry even if portal scope changes.

## Evidence

- [`src/middleware.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/middleware.ts)
- [`src/lib/auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/auth.ts)
- [`src/lib/session.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/session.ts)
- [`src/lib/scope.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/scope.ts)
- [`src/lib/gateway.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/gateway.ts)
- [`src/pages/api/auth/callback.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/auth/callback.ts)
- [`src/pages/view-as.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/view-as.ts)
- [`src/pages/index.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/index.astro)
- [`src/pages/analytics.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/analytics.astro)
- [`src/pages/api/announcement.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/announcement.ts)
- [`src/pages/api/review.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/review.ts)
- [`test/portal.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/portal.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/wrangler.jsonc)
- [`src/lib/drafts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/drafts.ts)
- [`src/lib/cuts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/cuts.ts)
- [`src/lib/diff.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/diff.ts)
- [`src/pages/api/cuts/play.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/cuts/play.ts)
- [`src/pages/api/cuts/upload.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/cuts/upload.ts)
- [`src/pages/api/cuts/deliver.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/cuts/deliver.ts)
- [`src/pages/api/cuts/fingerprint.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/api/cuts/fingerprint.ts)
- [`src/pages/reviews/[id].astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/pages/reviews/%5Bid%5D.astro)
- [`src/components/ReviewPlayer.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/components/ReviewPlayer.vue)
- [`test/drafts.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/drafts.test.ts)
- [`test/diff.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/diff.test.ts)
- [`test/audio.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/audio.test.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/env.cue)
