## Context

Source snapshot for `projects/rawkode.academy/platform/studio-recording-ingest` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Accept only the recording contract

The queue handler filters PutObject, CopyObject and CompleteMultipartUpload for `studio/recordings/<session>/<recording>/ready.json`. Version one binds the marker location, source extension (MKV, MP4 or WebM), source beneath that recording and `videos/<videoId>/`. The marker's source bucket is compared with the notification bucket and its source ETag with the ETag of the R2 source object. The consumer has D1, recordings R2 and the VideoProcessing service binding. Registration of the bucket notification is a separate deployment dependency.

### Distinguish delivery, ownership and dispatch

D1 keys events by bucket, key and event ETag with a 120-second owner lease. The permanent video claim binds video, session, recording, bucket, source key, ETag, format and output prefix. A deterministic token over those fields becomes the transcode job ID. Migration 0003 renames the former `cloud_run_execution` columns to `job_reference`, which holds the returned video-processing job ID. Processing owns the running and terminal status updates.

## Operational limits and recovery

The consumer logs exceptions and requests retry. Missing event ETag and malformed markers can throw, whereas stale events, invalid source identity and ownership conflicts are recorded as rejected. Batches contain up to five messages with five retries before the dead-letter queue. Inspect the event owner, claim and status together. A failed start can leave queued status. Claims do not expire with event leases and cannot constrain writers that bypass ingest.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/src/main.ts)
- [`src/contracts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/src/contracts.ts)
- [`src/processing.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/src/processing.ts)
- [`data-model/0000_recording_ingest.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/data-model/0000_recording_ingest.sql)
- [`data-model/0001_video_output_claims.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/data-model/0001_video_output_claims.sql)
- [`data-model/0002_event_processing_lease.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/data-model/0002_event_processing_lease.sql)
- [`data-model/0003_job_reference.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/data-model/0003_job_reference.sql)
- [`tests/contracts.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/tests/contracts.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/wrangler.jsonc)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/README.md)
- [`/projects/rawkode.academy/platform/video-processing/src/worker.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/video-processing/src/worker.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/platform/studio-recording-ingest/env.cue)
