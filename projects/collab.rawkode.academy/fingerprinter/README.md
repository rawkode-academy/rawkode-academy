# fingerprinter

Works out, on the server, what changed between two cuts of a partner review.
The review page compares a fingerprint of each cut (one 32x18 greyscale frame per
second, `src/lib/fingerprint.ts`); this makes the fingerprint when a cut lands in
the drafts bucket, so nobody has to open a page or upload from a particular browser.

```
R2 drafts bucket  --object-create reviews/*/v*.mp4-->  queue collab-fingerprinter
   --> worker.ts (Worker: dispatch.ts consumer)  --signed read and write URLs-->  Durable Object Fingerprinter
   --> its Cloudflare Container (Dockerfile, job.ts): ffmpeg over the cut, PUT reviews/<review>/v<N>.fp
```

No Google Cloud. The container holds no bucket credentials: the Worker signs a read URL for the cut and a write URL for the
fingerprint (3 hours each) and passes them as environment variables. There is one Durable Object per cut, so a redelivered
queue message waits on the run in flight instead of starting a second container. The container exits when it is done; the
Worker then checks that the `.fp` exists, and retries the message (2 minutes later, up to 8 times, then the dead-letter queue) if not.

- `extract.ts`: ffmpeg fingerprinting of a path or URL. Output frame k is the frame showing mid-way through second k.
- `job.ts` and `Dockerfile`: what runs in the container.
- `dispatch.ts`: notification filtering, URL signing, the run and its check. Plain TypeScript so it runs in Node tests.
- `worker.ts` and `wrangler.jsonc`: the Worker entry, the Durable Object that owns the container, and the container, queue and migration config.
- `provision.sh`: creates the queue, the dead-letter queue and the R2 notification if they are missing.

A cut that already has a `.fp` is skipped, so the browser's upload-time fingerprint and this container don't fight.

Tests: `test/extract.test.ts` (ffmpeg on generated video), `test/job.test.ts` (the job streaming over ranged HTTP and PUTting its result), `test/dispatch.test.ts` (notification filtering, the run, the stored-fingerprint check, retries).

## Deploy

CI does it. A push to main that touches this directory runs `fingerprinterDeploy` after the portal's `deploy`: it runs `provision.sh`, then `wrangler deploy -c fingerprinter/wrangler.jsonc`, which builds the image (the runner needs Docker) and rolls the container out. Pull requests run `fingerprinterDryRun`, which builds the same image. Nothing is created by hand.

To check it live, put a short MP4 at `reviews/<test-review>/v1.mp4` in the drafts bucket and watch for `reviews/<test-review>/v1.fp`.

A fingerprint is also made in the uploader's browser and is the fallback for a cut with none.
