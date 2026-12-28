## Context

Source snapshot for `projects/rawkode.academy/platform/email-service` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Separate transport from selection

The Worker exposes three RPC methods for service, marketing and transactional mail. HTTP returns ok on `/health` and otherwise 404. The caller supplies recipient details, subject, HTML and plain text, optional reply-to and management URLs. The Worker uses its configured sender and a multipart message. Its implementation makes no preference lookup even though configuration binds `EMAIL_PREFERENCES`. Callers own authorisation, recipient eligibility and trustworthy content.

### Keep delivery receipts narrow

A resolved send produces a locally generated message ID and an `email.sent` analytics event with recipient information and subject. These are sensitive operational data. Observability routes logs and traces to configured destinations. The returned ID does not establish inbox delivery.

## Operational limits and recovery

The worker keeps no durable outbox, retry key or recipient history. A provider exception is logged and returned as a failure. A missing analytics binding or failed analytics fetch logs a problem independently. An ambiguous send response calls for checking provider evidence before repeating a message.

## Evidence

- [`rpc/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-service/rpc/main.ts)
- [`rpc/rpc-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-service/rpc/rpc-service.ts)
- [`rpc/__tests__/rpc-service.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-service/rpc/__tests__/rpc-service.test.ts)
- [`rpc/__mocks__/cloudflare-email.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-service/rpc/__mocks__/cloudflare-email.ts)
- [`cloudflare.config.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-service/cloudflare.config.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/email-service/env.cue)
