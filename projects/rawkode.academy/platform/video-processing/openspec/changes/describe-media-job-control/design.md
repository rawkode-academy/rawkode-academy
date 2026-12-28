## Context

Source snapshot for `projects/rawkode.academy/platform/video-processing` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Keep the job in a Durable Object

The `VideoProcessing` entrypoint parses `start` requests and offers `status(kind, jobId)`. The queue consumer uses the same start path. One object named by kind and job ID keeps the resolved spec, state, attempts and report. A ten-minute alarm watch keeps the container under observation. The container reports to `POST /__job/finished` through the object gateway.

### Limit each container to its own objects

Callers choose safe key segments and are trusted to choose the proper source and destination. The container starts with Internet access disabled. The intercepted `content.r2` host exposes the source and readable outputs, range reads, exact MP3 writes or writes under a transcode prefix, including multipart transfers and copies. The gateway checks the resolved job permissions.

### Publish the master playlist last

The container uses ffprobe and ffmpeg. A transcode copies a distinct Matroska source or remuxes MP4 or WebM, extracts audio and uploads segments during encoding. It writes rendition playlists before the master. The Worker maintains `transcode-status.json` with video ID, source format, key and bucket, output prefix and optional Studio session, recording and ETag.

## Operational limits and recovery

Malformed messages are logged and acknowledged. Start exceptions request a 60-second retry with eight retries configured before the dead-letter queue. A reported failure ends the job. A terminal R2 status write can fail after settlement, so compare object status, container logs and the stored job summary. Reusing a settled ID retrieves that job even when outputs are incomplete.

Output writes are independent. A failed transcode may leave segments under its prefix. An existing original or playlist alone cannot establish which recording completed. The local job tests use a substitute bucket and local media tooling.

## Evidence

- [`src/worker.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/src/worker.ts)
- [`src/contracts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/src/contracts.ts)
- [`src/controller.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/src/controller.ts)
- [`src/gateway.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/src/gateway.ts)
- [`test/contracts.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/test/contracts.test.ts)
- [`test/controller.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/test/controller.test.ts)
- [`test/gateway.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/test/gateway.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/wrangler.jsonc)
- [`Dockerfile`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/Dockerfile)
- [`container/job.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/container/job.ts)
- [`container/gateway.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/container/gateway.ts)
- [`container/ladder.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/container/ladder.ts)
- [`container/mp3.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/container/mp3.ts)
- [`container/transcode.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/container/transcode.ts)
- [`test/job.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/test/job.test.ts)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-processing/env.cue)
