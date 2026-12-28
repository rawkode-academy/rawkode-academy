## Context

Source snapshot for `projects/rawkode.academy/content` at `2d97f2d918f6571a98135881bd00183a2bc3b4f7`. The evidence below describes the checkout, without a production check.

## Decisions

### Separate object storage from public access

The generated HTTP-only Worker maps the content domain to the content bucket and analytics binding. Preflight returns 204. Health and a disallow-all robots file are local responses. The path without its first slash selects a key. The Worker checks the Studio recording prefix before cache or storage. Other keys have no session check here. Cross-origin resource policy permits media use on isolated course and embed pages and assets advertise noindex.

### Use different freshness windows

Video transcode status is no-store. Thumbnail variants have a one-hour lifetime. HLS playlists use five minutes in browsers and an hour in shared caches. Matched media and captions have one day. Other keys default to five minutes. Only a cacheable GET without a parsed range or conditional headers checks the default cache under the full request URL. R2 receives the original condition headers. HEAD reads metadata directly.

## Operational limits and recovery

The method list in CORS is not an explicit allow-list in the handler. Unrecognised range syntax falls through to an ordinary read. An open-ended offset requests up to 1048577 bytes because the computed end is inclusive. Cache writes and podcast tracking run in the background with rejected promises suppressed. A `podcast.download` event records a successful original MP3 GET, including a range or cache hit. This is a request count, not unique listeners or completed plays.

## Evidence

- [`service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/service.cue)
- [`http/content-handler.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/content-handler.ts)
- [`http/public-key-policy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/public-key-policy.ts)
- [`http/cache-policy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/cache-policy.ts)
- [`http/http-service.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/http-service.ts)
- [`http/http-service.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/http/http-service.test.ts)
- [`/projects/rawkode.academy/codegen/platform-service.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/codegen/platform-service.cue)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/2d97f2d918f6571a98135881bd00183a2bc3b4f7/projects/rawkode.academy/content/env.cue)
