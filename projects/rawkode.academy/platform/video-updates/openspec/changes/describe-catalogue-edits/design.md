## Context

Source snapshot for `projects/rawkode.academy/platform/video-updates` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Identify the operation before touching catalogue rows

The `VideoUpdates` binding exposes `preview`, `update`, `schedule` and `status`. It trusts the caller for authentication and audit identity; the source comments say the caller is the Rawkode Tools MCP, which passes the operator as the actor. The audit D1 retains actor, request, sections, status, flags and the snapshot. A request ID deduplicates the operation without comparing payloads and deterministically derives the new video ID for scheduling. IDs default to fresh values. Failed workflow creation drops its queued row.

### Apply selected slices in order

The Workflow validates first, then saves current rows for active steps. It can upsert people and links, patch video fields including a structured description, replace credits and legacy guests, technology, chapter and collaboration sets, link a show or course module and replace the named channel mappings. For modules only the video link is restored. Reversal is application-level compensation across D1 databases. The per-video lock does not serialize edits to people shared by different videos.

## Operational limits and recovery

A failed restoration records `rollback_failed` and emits an alert. Inspect the snapshot and affected stores before resubmission. Public `GET /status` returns counts and times only: every `rollback_failed` row, open edits older than 30 minutes, succeeded rows created over ten minutes ago without publication, 24-hour counts of failed, rejected and succeeded edits, and the latest row's time and status. Any other path answers `not_found` with HTTP 200. `GET /health` only identifies the process. Cache, thumbnail, analytics and queue failures can occur after success. A repeated request ID will not restart these steps.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/main.ts)
- [`src/request.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/request.ts)
- [`src/validate.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/validate.ts)
- [`src/store.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/store.ts)
- [`src/sections.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/sections.ts)
- [`src/workflow.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/workflow.ts)
- [`src/thumbnail.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/src/thumbnail.ts)
- [`test/updates.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/test/updates.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/wrangler.jsonc)
- [`/projects/rawkode.academy/platform/youtube-sync/src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-sync/src/main.ts)
- [`/.github/workflows/video-updates-monitor.yml`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/.github/workflows/video-updates-monitor.yml)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-updates/env.cue)
