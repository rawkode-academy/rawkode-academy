## Context

Source snapshot for `projects/rawkode.academy/website` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Build selected routes from live collections

Astro uses the Cloudflare adapter with server output and no trailing slash. The article and series loaders compile repository files. Thirteen other collections use the live loader, including courses, modules, supporters and seasons. Route flags matter. The watch and lesson detail pages, article HTML and Markdown, article sitemap and combined RSS endpoint opt into prerendering. New static paths need a new build even after a successful cache purge. Watch paths enumerate video slugs. That permits a scheduled stream to have a landing page before it belongs in the combined feed.

### Use one search function for the page and palette

The index is rebuilt from the content layer for video, article, news, course, learning path, show and technology entries. It keeps links, display text, optional dates and keywords. Each term earns 5 for a title prefix or 4 elsewhere in the title, plus 2 in keywords and 1 in the description. Order is descending score, then newest date and then alphabetical title. The JSON API advertises five minutes to browsers and one hour to shared caches.

### Separate the deployment gates from general tests

The project build runs the shell audit, design system build, interaction and server rendering suites, Astro checks and compilation. Cuenv supplies the Nix toolchain and production environment to deployment tasks. Main and preview have separate tasks. The source audit tracks pages and recipes. A clean result leaves other Vitest suites and deployed routes unverified.

### Cache the gateway payload separately from the page

An eight-second GraphQL request prefers the API binding. A binding exception before timeout or a recognised unbound local service response permits endpoint fallback. Per-isolate promises share reads by generation, operation and variables. KV keeps a result for one day and a last good copy across generations for seven days. The normal memo lifetime is five minutes. A stale result is retried after a much shorter 30-second memo. Page tags and freshness are computed separately, with a default hour of freshness and a day of stale-while-revalidate, shortened for imminent publication, settling or stale data.

### Advance the generation before purging

The authenticated POST accepts up to 1,000 tags or all collections. Tags have 1 to 1,024 characters without whitespace or commas. Entity tags expand to include their collections. CDN batches contain up to 30 tags and repeat after 50 seconds unless settling is disabled. A disabled Astro cache leaves an empty purged list. The hourly Worker compares a manifest in CONTENT_CACHE, preserving prior entries for optional sources that fail. It logs counts, duration and a sample of changes.

### Resolve sessions only where needed

The middleware skips prerendered and development requests. A normal browser sign-in uses OIDC with PKCE. A real navigation sets a ten-minute, HTTP-only verifier cookie and redirects. The callback consumes the verifier, exchanges the code, requests userinfo and requires a subject and username. It writes a seven-day session by random ID when SESSION is bound and issues a SameSite Lax, HTTP-only cookie with Secure on HTTPS. The middleware looks up the local session first, then tries the provider cookie. The callback can issue a cookie without a KV write when the binding is absent. The state parser decodes the return target with a root fallback. The same-origin check on the referer fallback does not validate every state value, and a `returnTo` query value is encoded into the state and used as the redirect target without validation.

### Allow a narrow bearer surface

An Authorization header on the listed game routes selects Identity's mobile session check in production. Kubele stats allow GET and POST. CNIcon exposes reads for rounds, status, stats, leaderboard and achievements, and POST for score. The static achievement definitions have their own public mobile endpoint. Island game RPCs are separate. The local game bypass is forced off in the production Cuenv environment.

### Keep personal changes separate from static assets

The watch page uses a private position endpoint. Its GET supplies user and video variables to the API binding without forwarding browser credentials, so a zero position can indicate a read failure. POST floors seconds and sends the current user to the watch-history writer. Weekly CNIcon submissions validate integer score (0–10000), correct count (0–5), category fields and flags before using the leaderboard and achievement bindings. The server accepts client-reported results subject to those checks.

### Keep the live signal separate from notifications

The no-store live-state endpoint polls the Studio service with a trimmed video slug. The parser needs an affirmative live flag and nonblank playback URL. Incomplete session metadata can be omitted. The live gate helper considers the live designation, confirmed state, upcoming status and four-hour window from publication. The old RealtimeKit webhook acknowledges event objects without creating notifications. Studio owns the Stream confirmation.

### Bound browser input and build snapshots on a schedule

The browser endpoint forwards events through the analytics RPC with origin, authenticated user when present, user agent, network, geography and automation signals from the request. It checks the envelope. The collector owns individual records. At 09:30 UTC the Worker builds a seven-day KV snapshot from Basin queries and Academy video and course metadata. The hourly run can fill a missing snapshot. The internal analytics page checks a configured email allow-list outside development and hides its existence with 404. Public views from reconciliation are best effort.

### Apply abuse checks before sending enquiries

The public form covers the Partnership and other routes including Support the Academy. Its action validates input, handles a honeypot, derives a hashed address key for a five-per-minute rate limiter, verifies Turnstile and then uses the mail binding. An accepted submission indicates a successful send call. It makes no promise about inbox delivery or availability. Capacity is supplied by dated configuration in the site.

### Distinguish subscription stores

Newsletter actions use the preference RPC with a learner identifier for authenticated settings or a normalised email identifier for email signup. Course updates instead use the Resend contact API with an audience ID, preferring the authenticated email. A separate sponsor audience is contacted only with an opt-in and ID. The Astro session can remember signups by course audience. These stores do not constitute a single subscription record.

### Mount a known course and demo

The server-rendered noindex embed accepts course and demo, with resource as a demo alias. A Vite virtual module supplies the files and start command. The Vue client boots a WebContainer, writes the files, installs packages when a manifest is present, starts the command and listens for the preview URL. Course and embed middleware requests same-origin opener and require-corp embedder policies. The browser needs compatible isolation and network access for installation.

### Treat each example as an independent local application

Both complete-guide-zitadel examples specify `node server.js`. Their client reads the discovery endpoint and client ID from session storage, persists a PKCE verifier and tokens in local storage and calls the selected provider. These are demonstration credentials in the browser's storage, independent of the Academy session. Use isolated test accounts and clear local state after use.

## Operational limits and recovery

The numbered-lesson fallback only runs if the lesson route executes. Static path generation does not add every old alias. Some Vitest suites conflict with the source: the aggregate analytics test forbids `url_path` in every reach query while the web query reads it, and the SEO test caps article descriptions below 160 characters while one article description is longer. A full Vitest run was not repeated for this review, so no failure count is asserted. These observations do not establish production failures.

Invalidation distinguishes an absent token or KV binding (503), bad bearer (401), malformed body (400), generation write failure (500) and failed purge (502). Retrying after 502 can advance the generation again. A required source failure aborts detection. A failed CDN purge leaves the previous manifest available for the next run. The Worker logs failures and uses waitUntil. A gateway failure without a last good copy propagates. No live CDN invalidation was performed.

Sign-in failures can redirect to a reason code or return 502 for missing username. Browser authentication errors are logged and can leave a request anonymous. Mobile identity outages and invalid session shapes yield 503. The weekly score, stats and unlock writes do not form a transaction. A retry that sees an existing score returns early and cannot be relied on to repair missed achievements.

The snapshot job logs skipped runs if a token or KV is absent and reports refresh exceptions. A failed build before put leaves the existing snapshot until expiry. A 204 from browser ingestion also covers a do-not-track request and does not prove a stored record. The web reach query extracts paths during aggregation, contrary to one test expectation. There is no claim of current audience numbers here.

A failed challenge and a rate-limit rejection have distinct form outcomes. An unavailable verifier, rate limiter or email service can return a mailto fallback. Course signup without an email reports a bad request. A sponsor write failure after the course write yields an unconfirmed sponsor result. These checks do not send real mail or verify a production contact.

The oauth-pkce-demo server uses ES modules and serves its static client on the configured port or 3000. The oauth-pkce-app manifest also declares modules but its JavaScript server calls require. The configured command exits with ReferenceError under Node. That example's Bun script selects a different TypeScript entrypoint. A running WebContainer and a real provider exchange were not verified.

## Evidence

- [`astro.config.mts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/astro.config.mts)
- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/package.json)
- [`scripts/check-academy-shell.mjs`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/scripts/check-academy-shell.mjs)
- [`scripts/wrangler-deploy.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/scripts/wrangler-deploy.ts)
- [`src/content.config.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/content.config.ts)
- [`src/live.config.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/live.config.ts)
- [`src/lib/articles/loader.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/articles/loader.ts)
- [`src/lib/live-content/loader.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/loader.ts)
- [`src/pages/read/[...slug].astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/read/%5B...slug%5D.astro)
- [`src/pages/read/[...slug].md.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/read/%5B...slug%5D.md.ts)
- [`src/pages/sitemaps/articles.xml.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/sitemaps/articles.xml.ts)
- [`src/pages/courses/[course]/[slug].astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/courses/%5Bcourse%5D/%5Bslug%5D.astro)
- [`src/pages/watch/[...slug].astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/watch/%5B...slug%5D.astro)
- [`src/pages/api/feeds/all.xml.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/feeds/all.xml.ts)
- [`src/lib/content.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/content.ts)
- [`src/lib/search/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/search/index.ts)
- [`src/pages/search.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/search.astro)
- [`src/pages/api/search.json.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/search.json.ts)
- [`src/tests/route-publication.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/route-publication.test.ts)
- [`src/tests/course-content-contracts.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/course-content-contracts.test.ts)
- [`src/tests/seo-m1-head-schema.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/seo-m1-head-schema.test.ts)
- [`src/tests/seo-m2-sitemaps-feeds.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/seo-m2-sitemaps-feeds.test.ts)
- [`src/tests/seo-m3-editorial-watch.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/seo-m3-editorial-watch.test.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/wrangler.jsonc)
- [`src/worker.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/worker.ts)
- [`src/middleware.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/middleware.ts)
- [`src/lib/live-content/gateway.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/gateway.ts)
- [`src/lib/live-content/kv-cache.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/kv-cache.ts)
- [`src/lib/live-content/cache-control.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/cache-control.ts)
- [`src/lib/live-content/personalisation.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/personalisation.ts)
- [`src/lib/live-content/change-detection.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/change-detection.ts)
- [`src/lib/live-content/invalidate.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/live-content/invalidate.ts)
- [`src/pages/api/cache/invalidate.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/cache/invalidate.ts)
- [`src/tests/live-content/kv-cache.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/live-content/kv-cache.test.ts)
- [`src/tests/live-content/invalidate.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/live-content/invalidate.test.ts)
- [`src/tests/live-content/change-detection.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/live-content/change-detection.test.ts)
- [`src/tests/live-content/cache-control.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/live-content/cache-control.test.ts)
- [`src/middleware/auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/middleware/auth.ts)
- [`src/lib/auth/server.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/auth/server.ts)
- [`src/lib/auth/mobile.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/auth/mobile.ts)
- [`src/pages/api/auth/sign-in.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/auth/sign-in.ts)
- [`src/pages/api/auth/callback.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/auth/callback.ts)
- [`src/pages/api/auth/me.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/auth/me.ts)
- [`src/pages/api/watch-position.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/watch-position.ts)
- [`src/pages/api/games/cnicon/score.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/games/cnicon/score.ts)
- [`src/pages/api/games/kubele/stats.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/games/kubele/stats.ts)
- [`src/pages/api/mobile/cnicon-achievements.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/mobile/cnicon-achievements.ts)
- [`src/pages/api/games/ski/game-result.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/games/ski/game-result.ts)
- [`src/lib/studio-live.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/studio-live.ts)
- [`src/pages/api/studio/live-state.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/studio/live-state.ts)
- [`src/pages/api/webhooks/realtimekit/stream-started.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/webhooks/realtimekit/stream-started.ts)
- [`src/pages/api/e.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/api/e.ts)
- [`src/lib/analytics/track.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/analytics/track.ts)
- [`src/lib/analytics/snapshot.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/analytics/snapshot.ts)
- [`src/lib/analytics/reach.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/analytics/reach.ts)
- [`src/pages/analytics.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/analytics.astro)
- [`src/pages/internal/analytics.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/internal/analytics.astro)
- [`src/tests/studio-live.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/studio-live.test.ts)
- [`src/tests/first-party-analytics.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/first-party-analytics.test.ts)
- [`src/tests/analytics-reach.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/analytics-reach.test.ts)
- [`src/tests/analytics-snapshot.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/analytics-snapshot.test.ts)
- [`src/actions/partnership.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/actions/partnership.ts)
- [`src/lib/partnerships.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/lib/partnerships.ts)
- [`src/actions/newsletter.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/actions/newsletter.ts)
- [`src/actions/courses.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/actions/courses.ts)
- [`src/pages/organizations/partnerships/index.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/organizations/partnerships/index.astro)
- [`src/pages/organizations/support-our-work/index.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/organizations/support-our-work/index.astro)
- [`src/tests/partnership-action.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/partnership-action.test.ts)
- [`src/tests/course-signup.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/course-signup.test.ts)
- [`src/pages/embed/webcontainer.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/pages/embed/webcontainer.astro)
- [`src/middleware/cors.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/middleware/cors.ts)
- [`src/utils/vite-plugin-webcontainer-demos.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/utils/vite-plugin-webcontainer-demos.ts)
- [`src/utils/webcontainer-loader.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/utils/webcontainer-loader.ts)
- [`src/components/courses/WebContainerEmbed.vue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/components/courses/WebContainerEmbed.vue)
- [`src/tests/webcontainer.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/tests/webcontainer.test.ts)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/.webcontainer.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/.webcontainer.json)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/package.json)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/server.js`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/server.js)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/.webcontainer.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/.webcontainer.json)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/package.json)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/server.js`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/server.js)
- [`src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/public/app.js`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-demo/public/app.js)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.academy/website/env.cue)
