# fingerprinter

Works out, on the server, what changed between two cuts of a partner review.
The review page compares a fingerprint of each cut (one 32x18 greyscale frame per
second, `src/lib/fingerprint.ts`); this makes the fingerprint when a cut lands in
the drafts bucket, so nobody has to open a page or upload from a particular browser.

```
R2 drafts bucket  --object-create reviews/*/v*.mp4-->  queue collab-fingerprinter
   --> dispatch.ts (Worker)  --jobs.run, two signed URLs-->  Cloud Run job collab-fingerprint-job
   --> job.ts: ffmpeg over the cut, PUT reviews/<review>/v<N>.fp
```

Same shape as `studio-recording-ingest` and the transcoding job. The job holds no
bucket credentials: the Worker signs a read URL for the cut and a write URL for the
fingerprint (3 hours each), and passes them as environment overrides.

- `extract.ts`: ffmpeg fingerprinting of a path or URL. Output frame k is the frame showing mid-way through second k.
- `job.ts` and `Dockerfile`: the Cloud Run job. Build from the portal directory: `npm run fingerprinter:image`.
- `dispatch.ts` and `wrangler.jsonc`: the queue consumer. A cut that already has a `.fp` is skipped, so the browser's upload-time fingerprint and this job don't fight.

Tests: `test/extract.test.ts` (ffmpeg on generated video), `test/job.test.ts` (the job streaming over ranged HTTP and PUTting its result), `test/dispatch.test.ts` (notification filtering, the Google JWT, the job request, retries).

## Rollout (in this order; nothing here is created by CI)

1. Push the image: `npm run fingerprinter:image`, then `docker push` it (the same registry and habit as `tasks/transcoding-job`).
2. Create the Cloud Run job `collab-fingerprint-job` in `rawkode-academy-production` / `europe-west2` from that image: 1 task, `FINGERPRINT_SOURCE_URL` and `FINGERPRINT_TARGET_URL` supplied per run, 2 vCPU / 2 GiB, a task timeout of 1 hour, 1 retry.
3. Let the service account in the `GCP_SERVICE_ACCOUNT_JSON` secret run it: `run.jobs.runWithOverrides` on that job.
4. `npm run fingerprinter:queues`, then `npm run fingerprinter:deploy` (or `cuenv task fingerprinterDeploy`), then `npm run fingerprinter:notify`.
5. Upload a short cut to a test review and watch for `reviews/<review>/v<N>.fp` appear in the drafts bucket.

A fingerprint is also made in the uploader's browser and is the fallback for a cut with none; the dispatcher
skips any cut that has one.
