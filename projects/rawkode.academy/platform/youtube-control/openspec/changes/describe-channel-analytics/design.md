## Context

Source snapshot for `projects/rawkode.academy/platform/youtube-control` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Separate collection from channel mutations

The 08:17 UTC cron starts a date-keyed sync and checks for the fixed channel and video history instances. Workflows validate the grant against the configured channel. Mapping reads use the video-channels binding and titles use the Academy API. Analytics is a collector binding. Basin SQL has a separate read credential. No HTTP route starts an upload or edits a video.

### Preserve observation time

Daily work includes channel reports, channel statistics, the mapped catalogue and per-video daily and traffic reports over 28 recent reporting days. Rows are CloudEvents from `rawkode-academy-youtube`. History uses 30-day windows for daily and daily traffic reports, or video daily only. For video totals the lake query takes the latest `fetchedAt` per day and external ID before summing.

## Operational limits and recovery

A revoked grant or wrong channel stops a collection step without retry. Other failures use four retries with exponential delays from two minutes and a ten-minute timeout. A 400 from the optional video traffic query is recorded as skipped. The monitor reads public `GET /status` including reconciliation details and video IDs, beyond the status-only README summary. `GET /health` says nothing about the grant. A failed initial workflow still has an ID, so a new backfill requires a separate run.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/main.ts)
- [`src/academy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/academy.ts)
- [`src/workflows.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/workflows.ts)
- [`src/collect.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/collect.ts)
- [`src/lake.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/lake.ts)
- [`src/reconcile.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/reconcile.ts)
- [`src/analytics.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/analytics.ts)
- [`src/google.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/src/google.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/wrangler.jsonc)
- [`test/acceptance.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/test/acceptance.test.ts)
- [`test/academy.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/test/academy.test.ts)
- [`test/collect.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/test/collect.test.ts)
- [`test/reconcile.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/test/reconcile.test.ts)
- [`infra/lake-queries.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/infra/lake-queries.sql)
- [`/.github/workflows/youtube-analytics-monitor.yml`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/.github/workflows/youtube-analytics-monitor.yml)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/README.md)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/youtube-control/env.cue)
