## Context

Source snapshot for `projects/rawkode.academy/platform/video-thumbnails` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Discovery precedes generation

At minute 17 the Worker queries `getAllVideos` through the API binding. It chooses the first technology with an ID, keeps its icon and terms, and probes R2 keys in groups of twenty. It starts selected Workflows sequentially. The discovery script can independently force a refresh by flag or update time. Public HTTP exposes only `GET /health` with browser binding presence.

### Reserve image generation for the background

The generator fetches the video details, requests an abstract Workers AI background, obtains the technology SVG and renders HTML with up to four guests. The browser renders a 1280 by 720 WebP into the content bucket. IDs start with a letter or digit and permit only letters, digits, underscore and hyphen within 128 characters.

## Operational limits and recovery

`thumbnails.scheduled` logs discovery, skip and start results. A missing browser or bad icon can still break a job after discovery. The generation step specifies three retries with exponential delay starting at a minute and a ten-minute timeout. A subsequent sweep can find an absent object again. The existence check is separate from the put, so concurrent starts can overlap.

## Evidence

- [`src/main.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/src/main.ts)
- [`src/contracts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/src/contracts.ts)
- [`src/schedule.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/src/schedule.ts)
- [`src/workflow.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/src/workflow.ts)
- [`src/generator.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/src/generator.ts)
- [`src/render.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/src/render.ts)
- [`scripts/videos.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/scripts/videos.ts)
- [`tests/schedule.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/tests/schedule.test.ts)
- [`tests/videos.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/tests/videos.test.ts)
- [`tests/workflow.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/tests/workflow.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/wrangler.jsonc)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/video-thumbnails/env.cue)
