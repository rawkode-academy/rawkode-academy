# video-processing

MP3 extraction and HLS transcoding, run by ffmpeg in Cloudflare Containers. It replaces the Cloud Run jobs
`mp3-extraction-job` and `transcoding-job`; nothing here talks to Google Cloud.

```
queue platform-video-processing  --\
                                     >-- Worker (src/worker.ts) --> Durable Object per job --> its Container (container/, Dockerfile)
RPC: env.VIDEO_PROCESSING.start() --/                                       ^                       |
                                                                            |  http://content.r2    v
                                                         ContentGateway (src/gateway.ts, R2 binding)  <-- the only way out of the container
```

## What a job is

Two kinds, both described in `src/contracts.ts`:

- `mp3`: `videos/<id>/<id>.mkv` (or `original.mkv`) to `videos/<id>/<id>.mp3`, 192 kbit/s 44.1 kHz.
- `transcode`: a source object to `original.mkv`, `original.mp3`, `<height>p/stream.m3u8` plus 4 second segments for every
  preset no taller than the source (2160 to 360), and the master `stream.m3u8`. Studio recordings pass a `studio`
  identity; the Durable Object then keeps `transcode-status.json` in the shape studio-recording-ingest reads
  (`running`, then `complete` or `failed`).

Every job has a `jobId`. The same id is the same job: a queue redelivery, or a caller that timed out and sends again, finds the
Durable Object that already owns it and gets its state back instead of starting a second container.

## Why it has no credentials

The container is started with `enableInternet: false`. The Durable Object registers `content.r2` as an outbound intercept, so
the container's `http://content.r2/<key>` requests are handled by `ContentGateway` in the Worker, which has the bucket binding
and checks each request against what that job may touch: read its source, write only its output key or prefix. Nothing else can
leave the container, and there is no key to leak or rotate.

The gateway speaks plain HTTP (range reads, PUT, multipart, server-side copy, and `POST /__job/finished`); see the header of
`src/gateway.ts`.

## Limits it is built around

A container is at most 4 vCPU, 12 GiB and 20 GB of disk (`standard-4`, used for transcoding; `standard-1` for MP3).

- The source is never stored: ffmpeg reads it over HTTP with range requests. A non-Matroska source is remuxed to disk to make
  `original.mkv` and deleted once uploaded; a Matroska source is copied inside the bucket.
- One ffmpeg decodes the source once and splits it into every rendition. HLS segments are uploaded and deleted as they finish, so
  the disk holds seconds of output, not hours.
- A queue consumer cannot wait on a multi-hour container. The queue message only starts the job; the Durable Object watches it
  from an alarm that waits on the container (up to 10 minutes, then the next alarm takes over). That wait is also what keeps
  the object alive: an idle Durable Object is evicted within seconds and takes its container with it. The outcome comes from the
  container's own report; one that vanished without reporting is started again (up to 3 times in all). A job that runs for 12 hours is failed.

## Running a job

Backfill or one-off, from a machine with the Cloudflare token (`cuenv exec -e production -- ...`):

```sh
npm run enqueue -- mp3 <videoId> [<videoId>...]
npm run enqueue -- transcode <videoId>
npm run enqueue -- transcode <videoId> --source-key studio/recordings/<session>/<recording>/program.webm --format webm
```

From another Worker, bind the service and call `start` (the same request shape; `status(kind, jobId)` reads it back):

```jsonc
{ "services": [{ "binding": "VIDEO_PROCESSING", "service": "platform-video-processing", "entrypoint": "VideoProcessing" }] }
```

Failures are logged with the job id (`<jobId>: <kind> job failed: ...`, to Grafana with the Worker's other logs); a message that
cannot be started after 8 tries lands in `platform-video-processing-dlq`.

## Tests

`npm test` runs the gateway, the controller's decisions and the container's jobs against real ffmpeg: the container code runs
against `src/gateway.ts` over HTTP with an in-memory bucket, for MKV and WebM sources. `npm run check` type-checks the Worker,
the container and the scripts.

## Deploy

CI does it. A push to main that touches this directory runs `deploy`: it creates the queue and dead-letter queue if missing,
then `wrangler deploy`, which builds the image (the runner needs Docker) and rolls both container classes out. Pull requests run
the checks, the tests and `wrangler deploy --dry-run`, which builds the same image. Nothing is created by hand.
