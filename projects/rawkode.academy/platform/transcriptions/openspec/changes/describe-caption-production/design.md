## Context

Source snapshot for `projects/rawkode.academy/platform/transcriptions` at `0e53cc8b89db543010bea287d002be2adf806fa5`. The evidence below describes the checkout, without a production check.

## Decisions

### Submit work independently of completion

The Worker accepts POST, reads `HTTP_TRANSCRIPTION_TOKEN` and starts `TRANSCRIPTION_WORKFLOW`. GraphQL supplies the video and term sources. The workflow derives the storage video ID from the stream or thumbnail path and adds the title, episode, show, guests and technologies to its normalised keyterms. Workers AI receives the original MP3 and requested language.

### Keep intermediate artefacts

Under `videos/<videoId>` in the content R2 bucket, Nova-3 output goes to `transcription/deepgram.json`. The workflow reads it back for `captions/en.deepgram.vtt` and again for chunk review. It stitches accepted corrections, applies deterministic replacements and writes `captions/en.vtt`. The missing-caption scheduler pages latest videos in hundreds and defaults to a dry run.

## Operational limits and recovery

Missing catalogue entries, an unrecognisable asset path, missing audio or an unusable transcript can fail a step. Nova-3 has a seven-retry limit starting at ten minutes, review three starting at one minute, both exponential with 24-hour timeouts. A failed chunk can fall back locally. Inspect the workflow ID and intermediate keys before forcing a replacement. The handler logs the payload and errors can include transcript data. Restrict log access and keep credentials out of payloads.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/main.ts)
- [`src/workflow.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/workflow.ts)
- [`src/nova3.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/nova3.ts)
- [`src/vtt-chunk.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/vtt-chunk.ts)
- [`src/nova3.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/nova3.test.ts)
- [`src/vtt-chunk.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/src/vtt-chunk.test.ts)
- [`scripts/schedule_missing.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/scripts/schedule_missing.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/wrangler.jsonc)
- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/README.md)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/0e53cc8b89db543010bea287d002be2adf806fa5/projects/rawkode.academy/platform/transcriptions/env.cue)
