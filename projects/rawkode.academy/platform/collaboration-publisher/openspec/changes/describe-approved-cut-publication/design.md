## Context

Source snapshot for `projects/rawkode.academy/platform/collaboration-publisher` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Dispatch from the review outbox

The Worker has no public action and responds 404 to fetch. Every minute the scheduler takes the oldest ten queued rows from the review database. It creates or finds a Workflow named for review and attempt and conditionally marks the row running. The workflow requires that exact attempt, both sides' approvals on the approved version, a stored cut, a YouTube title and a 24 to 32 character lowercase alphanumeric video ID beginning with a letter.

### Cross the storage boundary before encoding

The copy goes from private drafts to the Academy content bucket at `studio/recordings/collaboration-reviews/<review>-v<version>/source.mp4`. A known byte count is checked on copy or reuse. This is no content digest check. The publisher README implies this copy can be fetched by anyone with the URL. The content Worker explicitly returns 404 for the Studio recording prefix, including the marker and source. Its public policy does allow the encoded outputs under `videos/` regardless of catalogue release. Bucket access through other routes is unverified. The adjacent `ready.json` marker (contract version 1) carries the copy ETag. Ingest and video-processing handle ownership and ffmpeg through their own bindings. The older README's rclone reference does not describe that current path.

### Join two independent results

The publisher calls the YouTube Uploads binding with unlisted privacy and a stable request ID per review and version. Upload progress is separate from HLS progress in D1. A matching completed status must also have the MKV, MP3 and master playlist. The final D1 batch updates publication and review. The configured internal address can receive success or failure through the email binding. Partner communication and the video, collaboration and channel catalogue rows remain separate.

## Operational limits and recovery

Copy and upload steps have separate timeouts and retries. A deferred upload sleeps to its retry time with a bound of eight waits. Encode polls are two minutes apart with six hours configured. Inspect dispatch logs and the outbox attempt, HLS status and YouTube status before a staff retry. A retry reuses an existing source, marker and upload identity. It cannot repair a missing bucket notification or replace an unrelated recording. An email failure need not undo published media.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/src/main.ts)
- [`src/publish.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/src/publish.ts)
- [`tests/publish.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/tests/publish.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/wrangler.jsonc)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/README.md)
- [`/projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/0001_cuts_approvals_publication.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/0001_cuts_approvals_publication.sql)
- [`/projects/rawkode.academy/platform/studio-recording-ingest/src/contracts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/src/contracts.ts)
- [`/projects/rawkode.academy/platform/video-processing/container/transcode.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/video-processing/container/transcode.ts)
- [`/projects/rawkode.academy/platform/youtube-sync/src/upload.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/youtube-sync/src/upload.ts)
- [`/projects/rawkode.academy/content/http/public-key-policy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/public-key-policy.ts)
- [`/projects/rawkode.academy/content/http/content-handler.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/content-handler.ts)
- [`/projects/rawkode.academy/content/http/http-service.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/http-service.test.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/collaboration-publisher/env.cue)
