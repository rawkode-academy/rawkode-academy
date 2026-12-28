## Context

Source snapshot for `projects/rawkode.academy/platform/youtube-sync` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Plan and authorise writes separately

Public GET routes are `/health` and `/status`. The admin bearer protects plan reports, individual diffs and POST operations. Plans in D1 compare mapped catalogue records with live snippets and classify changes, unchanged items, skips and errors. The renderer constrains titles to 100 characters and descriptions to 5000 bytes. It combines the body, a header with the site link, a valid chapter list, show, guest and technology lines, and the footer. The Images binding converts WebP to 1280 by 720 JPEG within 2 MiB. A source tag avoids redundant image pushes.

### Use different budgets for scheduled and recent changes

The 09:47 UTC cron plans and can queue up to 80 changes. A zero limit disables scheduled apply. With push enabled, `video.updated` builds an independent one-video plan and handles changes immediately with priority. The single-concurrency write queue consumes bulk and deferred work. D1 tracks Pacific-day usage. The bulk ceiling is 8000 units and priority work can use 9000. These are local accounting limits, not a guarantee of upstream quota.

### Record external progress in D1

Version-one `video.scheduled` events use the site's start time and requested privacy, defaulting to public if omitted. Steps record the broadcast, a dedicated stream unless a reusable stream is configured, binding, channel-link request and thumbnail progress. The link goes through `VideoUpdates`, an exception to a literal reading of the one-way sync description. The scheduled cleanup checks finished streams. `StreamKeys.get` retrieves the dedicated key on demand through RPC. It has no public HTTP route.

### Trust the publishing binding for review approval

`Uploads.upload` validates the request and reads a scoped MP4 from the media bucket. It defaults to unlisted and accepts explicit privacy, a title, description, file size up to 256 GiB and an optional playlist. D1 stores upload progress, including resumable session information. The configured daily start allowance is 90. Playlist insertion consumes 50 ordinary units. This path returns the YouTube ID to its caller without creating a catalogue mapping.

## Operational limits and recovery

The README's illustrative one-item dry run differs from the pinned `apply.json`, which requests priority for four selected videos with dry run disabled. Invoking the manual apply is a real write path. The logs retain snippet history and saved before-images. Rollback checks text for intervening edits but restores a saved image without an equivalent live-image comparison. Review both before requesting rollback.

Transient queue failures back off from 30 seconds to 15 minutes. The write queue allows six retries and the event queue five. A quota deferral is re-enqueued with at most twelve hours per hop. The counter bounds deferrals, so eight hops need not equal eight Pacific days. Inspect D1 dead letters, aggregate status, queue logs and the sync monitor. A scheduled plan can reconcile later catalogue differences.

A saved broadcast ID avoids repeating insertion on a later retry. A provider call and the following D1 checkpoint are separate, so an interruption between them still needs investigation. A delayed upload returns a retry time, a permanent failure returns its reason, and network or server failures throw for the publisher to retry. Compare the receipt with `Uploads.status` before another request. A successful upload can include a privacy warning.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/main.ts)
- [`src/academy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/academy.ts)
- [`src/render.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/render.ts)
- [`src/plan.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/plan.ts)
- [`src/store.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/store.ts)
- [`src/sync.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/sync.ts)
- [`src/queue.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/queue.ts)
- [`src/video-updated.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/video-updated.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/wrangler.jsonc)
- [`apply.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/apply.json)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/README.md)
- [`test/plan.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/test/plan.test.ts)
- [`test/sync.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/test/sync.test.ts)
- [`test/acceptance.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/test/acceptance.test.ts)
- [`/.github/workflows/youtube-sync-monitor.yml`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/.github/workflows/youtube-sync-monitor.yml)
- [`src/broadcast.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/broadcast.ts)
- [`src/streams.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/streams.ts)
- [`src/stream-keys.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/stream-keys.ts)
- [`src/uploads.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/uploads.ts)
- [`src/upload.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/upload.ts)
- [`src/google.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/google.ts)
- [`test/video-updated.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/test/video-updated.test.ts)
- [`test/upload.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/test/upload.test.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/env.cue)
