# YouTube analytics

A Cloudflare Worker that reads the Rawkode Academy channel's YouTube Analytics reports and sends every row to the Academy analytics lake.

Rows go, one CloudEvent each, to `rawkode-tools-observability-collector` through the `ANALYTICS` service binding. The collector persists them before acknowledging and delivers them to `analytics.events_archive` in the `rawkode-analytics` bucket, the same Basin lake as website and short-link analytics. Events use source `rawkode-academy-youtube` and type `youtube.<report>`; the row's dimensions and metrics are in `data`, next to `channelId`, `startDate`, `endDate` and `fetchedAt`.

| Report | Dimensions | Metrics |
| --- | --- | --- |
| `daily` | `day` | views, engaged views, watch minutes, average view duration/percentage, likes, comments, shares, subscribers gained/lost |
| `daily_traffic` | `day`, `insightTrafficSourceType` | views, watch minutes |
| `top_videos` | `video` (top 50 by views) | as `daily` |
| `traffic` | `insightTrafficSourceType` | views, watch minutes |
| `summary` | none | as `daily` |
| `video_daily` | `day`, `video` (every upload, 200 per query) | views, watch minutes, average view duration/percentage, likes, comments, shares, subscribers gained/lost |
| `video_traffic` | `insightTrafficSourceType`, `video` (sync window only) | views, watch minutes |
| `video` | none: the video catalogue | `video` (YouTube ID), `title`, `publishedAt` |
| `retention`, `concurrent_viewers` | per video, on request only | |

Dates are YouTube's `America/Los_Angeles` reporting days. YouTube revises recent days, so the same day is sent again on later runs: readers keep the latest `fetchedAt` per day (and per traffic source). [infra/lake-queries.sql](infra/lake-queries.sql) has the queries for views and watch time per day, views per traffic source per day, and per-video days joined to titles. Join to the website's videos on the YouTube ID (`data.video`); the catalogue's titles cover videos the website has no YouTube ID for.

## How it runs

- **Daily sync.** A cron at 08:17 UTC starts the `youtube-analytics-sync` Workflow (instance `sync-<UTC date>`), which collects the last 28 days of `daily`, `daily_traffic`, `top_videos`, `traffic` and `summary`, then lists the Academy's videos that have a YouTube ID (the `video-channels` service, read through its service binding, so course videos are included; YouTube-only uploads are not collected), sends the `video` catalogue (Academy titles where the video is a Video; blank for course videos), and collects the last 28 days of `video_daily` and `video_traffic` for every video in batches of 200. One retried step per report and batch. Re-sending recent days also repairs a day a failed run missed. If YouTube refuses the per-video traffic query, that step is skipped rather than failing the sync.
- **History.** The first cron after deploy also starts `youtube-analytics-backfill` once for the channel (instance `backfill-initial`: `daily` and `daily_traffic`) and once for videos (instance `backfill-videos-3`: `video_daily` for every video in that list), from `YOUTUBE_HISTORY_SINCE` (2015-01-01) in 30-day steps. `cuenv task backfill -e production` starts another (`SCOPE=videos` for per-video history); it is safe to repeat.
- **Credentials.** `YOUTUBE_CLIENT_ID`, `YOUTUBE_CLIENT_SECRET` and `YOUTUBE_REFRESH_TOKEN` live in Infisical at `/projects/rawkode-academy/platform/youtube-control` (production). `cuenv task consent` writes them; nothing else does. The YouTube Analytics API doesn't accept service accounts, so a channel owner's refresh token is unavoidable.
- **Deploy.** Tartan on `main` (`rawkode-academy-youtube-deploy / youtube-control-deploy`) runs the tests and `wrangler deploy --secrets-file secrets.env`, reading the three secrets and the Workers token from Infisical. Nothing is deployed from a laptop.
- **Alerts.** The Tartan `monitor` pipeline (`scripts/run-monitor.ts sync`, 10:47 UTC daily) reads `GET /status`. If today's sync didn't complete (or the initial backfill failed) it exits 1, and Tartan opens an issue "Scheduled pipeline rawkode-academy-platform-youtube-control / monitor is failing" that closes itself when the pipeline next passes. A revoked or expired grant (`invalid_grant`) stops the sync without retries and the issue says to run `cuenv task consent`.

## Going live

1. In Google Cloud, create a project with **YouTube Data API v3** and **YouTube Analytics API** enabled, an OAuth consent screen that is **Internal** (Workspace) or **published to Production** (in Testing, refresh tokens die after seven days), and a **Desktop app** OAuth client. Store its client ID and secret in 1Password at `op://Employee/565nub77bcoxqd5a77kbdets3q/youtube-control/client-id` and `.../client-secret`.
2. `cuenv task consent` in this directory. It reads the OAuth client from 1Password, opens Google consent (pick the Rawkode Academy channel), checks the grant is for exactly that channel, writes the client ID, client secret and refresh token to Infisical as the bootstrap machine identity (also from 1Password), and prints instructions to start the `rawkode-academy-youtube-deploy / youtube-control-deploy` pipeline in Tartan Builds.
3. Merge. CI deploys; the next 08:17 UTC cron runs the first sync and starts the backfill.

When the alert says the grant was revoked, repeat step 2.

## Endpoints

| Endpoint | Purpose |
| --- | --- |
| `GET /health` | Process health only. |
| `GET /status` | Today's (or yesterday's) sync instance and the initial backfill: `status` and `error` only. |

To run today's sync (and the initial backfill, if it hasn't started) now and see what reached the lake, start the `rawkode-academy-youtube-deploy / youtube-control-verify` pipeline in Tartan Builds.

## Tartan checks

In Tartan Builds, select `rawkode-academy-platform-youtube-control / check` and verify the
`standalone` task on the pull request head. This task checks the Nix flake
and runs the npm checks and tests in sequence with this project's lockfile.
It compiles the OAuth helper, imports the Google OAuth library and checks the backfill and verification scripts without starting a sync.
To reproduce the full check from the repository root, run

```sh
cuenv sync -A
cuenv ci --path projects/rawkode.academy/platform/youtube-control --pipeline check --all
```

## Verify locally

```sh
cuenv task check
cuenv task test
```

`test` builds the Worker and runs unit tests plus Miniflare tests of both Workflows with Google and the collector mocked, including a revoked grant. The service is excluded from the root Bun workspaces and has its own npm lockfile.

## Revoking access

Revoke the app in the Google account's security settings and delete the three secrets from Infisical; the next sync fails and the alert opens.

## Reconciliation and self-healing

The daily sync ends with a reconciliation (`src/reconcile.ts`). It sums the
lake's `youtube.video_daily` views per video (latest observation per day) and
compares them with the public view count the sync recorded three days earlier
(`youtube.video_stats`, from the Data API's `videos.list`, 50 IDs a call). The
Analytics API publishes a day about three days late, so the lake can't hold
today's public count; comparing with today's would flag every busy video. A
video with no count that old (a new one) isn't compared yet. A video the lake
undercounts by more than 5% plus 25 views is "drifting". That covers a newly
mapped video (never seen by the lake, so zero) and a hole in its history.
A video YouTube doesn't report at all (private, deleted, a wrong ID) has no count to compare, so
`sync.reconcile.unreportedPersistent` lists those missing two syncs running and the monitor names them.

- Drifting videos are backfilled the same day: the sync starts a
  `youtube-analytics-backfill` instance `heal-<date>` with `scope: "videos"`
  and `videoIds`, which loads their full history from `YOUTUBE_HISTORY_SINCE`.
- A video that was already drifting in yesterday's sync, after yesterday's heal,
  is `persistent`. `/status` reports `sync.reconcile` (`checked`, `drifting`,
  `worst`, `persistent`, `healing`, or `error`). The Tartan `drift` pipeline
  (10:52 UTC daily) fails for persistent drift or a reconciliation that can't
  run, which opens a Tartan issue, and the issue closes when the pipeline next
  passes.
- The reconciliation needs `BASIN_SQL_TOKEN` (Infisical, same folder as the
  Google credential, uploaded with the deploy). It never fails the sync.
