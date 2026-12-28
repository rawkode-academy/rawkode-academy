## Context

Source snapshot for `projects/rawkode.academy/platform/notifications` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Key registration to the endpoint

The website calls the Notifications binding with a subscription, dedupe key, subject, kind and display fields. The Worker checks HTTPS, a 65-byte uncompressed public key representation and a 16-byte auth value. It hashes the endpoint for lookup but D1 also holds the full subscription and optional user and agent. A second table links the dedupe key and endpoint to an intent. The RPC trusts the caller for identity and ownership. The fetch routes only expose health.

### Separate a live announcement from per-device delivery

Studio checks for production, an unset queued timestamp and a successful claim against the stream token before sending. A failed queue send triggers a best-effort release of that claim and propagates the error. Cancelling a guest invite or removing a guest from the room does not select a push audience.

### Claim each send before contacting the provider

A Studio queue message or RPC request selects a subject. A pass reads eligible intents in groups of up to 500. Title, body, tag, URL and data may be overridden for that send. Web Push uses configured VAPID material and a one-day TTL. The send table has a unique notification ID with attempt ID and count. Only the matching attempt may update its outcome.

## Operational limits and recovery

A failed attempt becomes eligible after 60 seconds and a stale claim after 15 minutes. A send accepted by the provider before an interrupted status write can still be repeated. Re-registration does not erase an existing sent row. The consumer logs subject results, attempt counts or queue failures. Wrangler allows ten messages per batch and five retries. This consumer configuration specifies no dead-letter queue. Inspect disabled state and send records before replay.

## Evidence

- [`src/contracts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/src/contracts.ts)
- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/src/main.ts)
- [`src/web-push.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/src/web-push.ts)
- [`data-model/migrations/0000_notifications.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/data-model/migrations/0000_notifications.sql)
- [`data-model/migrations/0001_notification_send_attempts.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/data-model/migrations/0001_notification_send_attempts.sql)
- [`tests/contracts.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/tests/contracts.test.ts)
- [`tests/main.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/tests/main.test.ts)
- [`tests/web-push.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/tests/web-push.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/wrangler.jsonc)
- [`/projects/rawkode.academy/website/src/actions/stream-notifications.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/website/src/actions/stream-notifications.ts)
- [`/projects/rawkode.studio/src/server/operations.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/operations.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/notifications/env.cue)
