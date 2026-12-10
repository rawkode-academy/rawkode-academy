# Studio Recording Ingest

Queue consumer for Rawkode Studio recording markers.

RealtimeKit recording output should be copied into `rawkode-academy-content` under:

```text
studio/recordings/{studioSessionId}/{recordingId}/{source-file}
studio/recordings/{studioSessionId}/{recordingId}/ready.json
```

The `ready.json` object is the durable handoff contract. R2 Event Notifications deliver that object-create event to this Worker through a Cloudflare Queue. The Worker validates the marker, stores an idempotency record in D1, and starts a transcode in `platform/video-processing` (ffmpeg in a Cloudflare Container) with the source object and target VOD prefix.

Each marker is also a one-time request to claim the canonical `videos/{videoId}/` VOD prefix. Before claiming, the Worker requires the marker source bucket to match the notification bucket and verifies that the source object exists with the same normalized ETag. The first immutable recording tuple for a video wins. Exact redeliveries of that recording are accepted for recovery from Worker failures and ambiguous dispatches; a different recording or changed source identity is terminally rejected before canonical status is written or a job is started. Claims do not expire automatically.

Queue delivery is separately claimed by event ID with a 120-second owner-token lease. Active duplicates are delayed and retried instead of acknowledged, so an uncatchable Worker exit cannot strand the final delivery. An expired `processing`, legacy `received`, or `validated` row can be reclaimed by exactly one new owner; every state transition is owner-guarded. `triggered` and `rejected` deliveries are terminal duplicates.

Starting a transcode is idempotent: the Worker derives a deterministic `STUDIO_DISPATCH_TOKEN` from the complete immutable recording identity, stores it in the canonical claim, and uses it as the job id when it calls `VIDEO_PROCESSING.start()`. `platform/video-processing` runs one Durable Object per job id and returns the job already started for an id instead of starting a second, so a redelivery, a lost response or a crash between the call and the D1 write can never run a recording twice. The returned job id is saved in the claim as `job_reference`.

## Ready Marker

```json
{
  "contractVersion": 1,
  "videoId": "rawkode-live-example",
  "studioSessionId": "rawkode-live-next",
  "recordingId": "recording-2026-06-06",
  "sourceBucket": "rawkode-academy-content",
  "sourceKey": "studio/recordings/rawkode-live-next/recording-2026-06-06/program.webm",
  "sourceEtag": "abc123",
  "sourceFormat": "webm",
  "outputPrefix": "videos/rawkode-live-example/"
}
```

## Cloudflare resources

The checked-in Wrangler configuration and resource scripts target production.
For a fresh isolated environment, use a separate account or explicitly isolated
database, buckets, queues and Wrangler config; verify those targets before
creating resources or deploying. Do not use the production resource-creation
scripts as a fresh-setup recipe.

The Worker needs:

- `DB`: D1 database `platform-studio-recording-ingest`, with every migration in `data-model/` through `0003_job_reference.sql` applied before the Worker is deployed.
- `RECORDINGS`: R2 bucket binding for `rawkode-academy-content`.
- Queue consumer for `platform-studio-recording-ingest`, with failures sent to `platform-studio-recording-ingest-dlq`.
- `VIDEO_PROCESSING`: service binding to `platform-video-processing` (entrypoint `VideoProcessing`), which runs the transcode. There are no Google Cloud credentials.

CI deploys on main: it applies the D1 migrations, then deploys. Pull requests run check, test and `wrangler deploy --dry-run`. `bun run verify:live` checks Cloudflare auth, the D1 schema, the queues, the Worker deployment and the R2 ready-marker notification.

Production held no recording events or claims when transcoding moved off Cloud Run, so there was nothing to quiesce or seed. If a pre-existing canonical VOD ever needs adopting, insert its claim with exactly the tuple verified in both its status document and its ready marker:

```sql
INSERT INTO studio_recording_vod_claims (
  video_id, recording_id, studio_session_id, source_bucket, source_key,
  source_etag, source_format, output_prefix, ready_marker_key
) VALUES (
  '<video-id>', '<recording-id>', '<session-id>', '<source-bucket>', '<source-key>',
  '<source-etag>', '<source-format>', 'videos/<video-id>/', '<ready-marker-key>'
);
```

The legacy YouTube and Descript importers write `videos/{videoId}/` without taking this claim; they must be routed through the same claim contract before the restriction on Studio-owned video IDs can be removed.

## Transcode Status

When a ready marker is accepted, the Worker writes:

```text
{outputPrefix}/transcode-status.json
```

with `status: "queued"` before starting the job (and never over a status that already exists). If starting fails, ingest leaves the status queued while the event row records the failure and the queue retries; starting again is idempotent. `platform/video-processing` then overwrites the same object with `status: "running"`, then `status: "complete"` when the HLS output is in place or `status: "failed"` if the job gives up.

Before claiming a new prefix, ingest also checks existing canonical state. A status document must contain the exact marker identity. A canonical stream without an attributable status, or a status belonging to another recording, is rejected without writing to the prefix. A matching completed status and stream bootstrap the durable D1 claim without running the transcode again.

## Validation

```bash
bun run check
bun run test
bun x wrangler deploy --dry-run
bun run verify:live
```
