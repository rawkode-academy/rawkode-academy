## Context

Source snapshot for `projects/rawkode.academy/platform/image-service` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Payloads are public rendering inputs

Astro exposes `GET /image` with a base64url JSON payload, `POST /image` for JSON and a separate HTML preview route. Both image paths trim text, apply defaults and coerce format to PNG. An optional image must parse as an absolute URL. This check does not constrain the host. The routes do not check a session, and input can appear in URLs and public caches.

### Cache by version and normalised data

A cache miss requires the Cloudflare execution context. Playwright launches the browser binding, waits for network idle on the rendered HTML, captures a 1200 by 630 viewport at scale one and closes the browser in a finally block. Cache writes use `waitUntil` on a clone. The ETag uses the template version and a digest of the canonical data.

## Operational limits and recovery

A changed remote asset at the same URL can retain the same ETag and cached pixels for three days. Inspect the HTML preview, headers and Worker errors separately. Payload errors are JSON 400s. Missing context or a browser failure propagates instead of producing a default screenshot. A successful response can precede cache persistence.

## Evidence

- [`src/lib/payload.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/src/lib/payload.ts)
- [`src/lib/render.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/src/lib/render.ts)
- [`src/pages/image.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/src/pages/image.ts)
- [`src/pages/preview.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/src/pages/preview.ts)
- [`src/test/image.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/src/test/image.test.ts)
- [`src/test/template-preview.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/src/test/template-preview.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/wrangler.jsonc)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/platform/image-service/env.cue)
