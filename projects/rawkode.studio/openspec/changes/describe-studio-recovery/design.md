## Context

Source snapshot for `projects/rawkode.studio` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Build on the current Studio descriptions

The ten capabilities from `describe-studio-today` are current specifications. The originating change is archived. This addition covers recovery decisions across live publishing and programme recording. The active `control-studio-guests` change still owns the proposed contributor-room revisions, guest removal and private messages. Its proposal predates the implemented guest controls. Its two-guest rehearsal remains open.

### Separate room access, programme state and distribution

Academy sign-in uses the identity flow and a session cookie. The operator, creator or recorded manager roles control a session. RealtimeKit supplies room media. Preview and Take consult admitted sources and revisioned control state. Stream accepts WHIP from the publishing browser. Production live state follows provider confirmation and a notification claim. A separate RTMPS or SRT input needs an external encoder for other destinations. Its rehearsal remains an external gate.

### Separate link cancellation from losing room access

The 72-hour, single-use defaults still apply. In `/api/studio/guests` a signed-in session manager can list invitations and their uses without recovering the original link. POST checks Origin and accepts `cancel-invite`, `remove` or `readmit` with the matching session and target. A cancelled or expired link refuses new redemptions. A prior guest can return unless barred from the session. This qualifies the expired-invite example in the current contributor-room spec.

### Recover after a guest removal

Studio saves the session removal before requesting provider deletion. A failed deletion leaves re-entry blocked and returns `providerRemoved: false` for retry. The guest’s access endpoint returns a removal flag. The removed page preserves access to local recordings. A manager can readmit the guest without a new invite. An in-flight join rechecks standing after the provider issues a token, deletes that participant and withholds the token if the guest was removed meanwhile. Managers and hosts cannot be removed this way.

### Check what a private message proves

The active proposal describes replies. The implemented producer flow looks up connected guest peers at send time, including multiple tabs, and addresses the chosen guest or all guests. A departed target reports a failure. The documented guest preset allows private receipt but disables sending. The tests exercise the recipient lists and UI callbacks. They do not verify a live preset, receipt by a device or a two-way conversation.

### Recover using the observed publisher

A producer tab keeps pending takeover information in session storage. The manager-only `GET /api/studio/stream` action `takeover-status` requires the session and 64-character lowercase hex lease observation. It returns a non-cacheable assessment without starting a publisher. Mutation requests also pass an origin check. D1 stores the cancellation and provider attempt independently of browser state. Each minute the Worker selects at most five eligible cleanups with production first and checks heartbeat freshness again when changing state.

### Keep recordings recoverable on the device

IndexedDB stores programme chunks and finalization metadata. The producer can download a local copy and separately confirm discard. A test or standalone recording stays local. A content-backed production recording can hand off via R2 to recording ingest. Contributor-local media stays separate from the programme. A recovery label describes the chunks in this browser and says nothing about the downstream transcode.

## Operational limits and recovery

A stale observation cannot stop a replacement publisher. An uncertain provider creation remains blocked pending reconciliation. The scheduled Worker warns about pending retirements. Inspect the attempt and account readiness before another start. Browser storage loss can remove the only local copy. Do not infer delivery from a download. The README’s deployment checklist still stops at migration `0011`. The verifier also checks `0012_guest_removals.sql` and the removals table. Neither a checklist nor a passing local suite establishes that a live database has been migrated. The Cuenv main pipeline contains migrations and deployment. The pull request pipeline gates a dry run.

## Evidence

- [`openspec/changes/archive/2026-12-26-describe-studio-today/tasks.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/changes/archive/2026-12-26-describe-studio-today/tasks.md)
- [`openspec/specs/live-publishing/spec.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/specs/live-publishing/spec.md)
- [`openspec/specs/programme-recording/spec.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/specs/programme-recording/spec.md)
- [`openspec/specs/contributor-room/spec.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/specs/contributor-room/spec.md)
- [`openspec/changes/control-studio-guests/proposal.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/changes/control-studio-guests/proposal.md)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/README.md)
- [`docs/platform-capabilities.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/docs/platform-capabilities.md)
- [`src/lib/auth/server.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/lib/auth/server.ts)
- [`src/pages/api/studio/invites.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/pages/api/studio/invites.ts)
- [`src/pages/api/studio/stream.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/pages/api/studio/stream.ts)
- [`src/server/studio.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/studio.ts)
- [`src/server/operations.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/operations.ts)
- [`src/server/whip-provider-lifecycle.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/whip-provider-lifecycle.ts)
- [`src/server/publisher-lease-sql.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/publisher-lease-sql.test.ts)
- [`data-model/0011_whip_provider_lifecycle.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/data-model/0011_whip_provider_lifecycle.sql)
- [`src/worker.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/worker.ts)
- [`src/components/StudioCanvas.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/components/StudioCanvas.vue)
- [`src/recording/recordingBackup.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/recording/recordingBackup.ts)
- [`src/recording/recordingBackup.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/recording/recordingBackup.test.ts)
- [`src/live/takeoverReadiness.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/live/takeoverReadiness.ts)
- [`src/live/takeoverReadiness.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/live/takeoverReadiness.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/wrangler.jsonc)
- [`openspec/changes/control-studio-guests/tasks.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/changes/control-studio-guests/tasks.md)
- [`openspec/changes/control-studio-guests/specs/private-messages/spec.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/openspec/changes/control-studio-guests/specs/private-messages/spec.md)
- [`src/pages/api/studio/guests.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/pages/api/studio/guests.ts)
- [`src/pages/api/studio/guest-access.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/pages/api/studio/guest-access.ts)
- [`src/server/guest-access.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/guest-access.ts)
- [`src/server/guest-control.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/guest-control.ts)
- [`src/server/guest-control.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/server/guest-control.test.ts)
- [`src/components/RemovedGuest.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/components/RemovedGuest.astro)
- [`src/guests/privateMessages.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/guests/privateMessages.ts)
- [`src/guests/privateMessages.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/src/guests/privateMessages.test.ts)
- [`data-model/0012_guest_removals.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/data-model/0012_guest_removals.sql)
- [`scripts/verify-live-schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/scripts/verify-live-schema.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.studio/env.cue)
