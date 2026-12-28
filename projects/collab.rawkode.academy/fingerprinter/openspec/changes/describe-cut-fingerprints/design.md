## Context

Source snapshot for `projects/collab.rawkode.academy/fingerprinter` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Select and sign only missing outputs

A separate Wrangler Worker consumes private draft creation events. `dispatch.ts` accepts a plain review ID and positive cut version. It checks sibling `.fp` and `.afp` objects and signs three-hour URLs for reading the MP4 and writing only absent outputs. The Internet-enabled container receives those temporary URLs instead of bucket credentials. The Durable Object is named by object key and monitors an already running container on redelivery.

### Share formats with the portal

The container uses ffmpeg and the portal's encoders. The default picture sample is a 32 by 18 greyscale frame midway through each second. Sound is based on mono 16 kHz PCM and per-second band levels. Output PUTs use application/octet-stream. The image build context includes the parent portal. The parent Cuenv project owns the dry run, provisioning and deployment tasks.

## Operational limits and recovery

An exit is insufficient proof of success. After monitoring, the dispatcher checks the missing objects again. A failure logs the key and error and requests a 120-second delay. Wrangler sets one message per batch, eight retries, a dead-letter queue and up to five basic instances. Presence checks do not validate stored fingerprint bytes or compare the original ETag. Overwriting a cut at the same key can leave stale comparison data.

## Evidence

- [`worker.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/worker.ts)
- [`dispatch.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/dispatch.ts)
- [`job.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/job.ts)
- [`extract.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/extract.ts)
- [`extract-audio.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/extract-audio.ts)
- [`Dockerfile`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/Dockerfile)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/wrangler.jsonc)
- [`provision.sh`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/provision.sh)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/fingerprinter/README.md)
- [`/projects/collab.rawkode.academy/env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/env.cue)
- [`/projects/collab.rawkode.academy/src/lib/drafts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/drafts.ts)
- [`/projects/collab.rawkode.academy/src/lib/fingerprint.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/fingerprint.ts)
- [`/projects/collab.rawkode.academy/src/lib/audio-fingerprint.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/src/lib/audio-fingerprint.ts)
- [`/projects/collab.rawkode.academy/test/dispatch.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/dispatch.test.ts)
- [`/projects/collab.rawkode.academy/test/job.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/job.test.ts)
- [`/projects/collab.rawkode.academy/test/extract.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/extract.test.ts)
- [`/projects/collab.rawkode.academy/test/audio.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/collab.rawkode.academy/test/audio.test.ts)
