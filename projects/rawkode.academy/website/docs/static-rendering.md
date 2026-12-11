# Static rendering

Content pages are prerendered at build time from the API gateway and served as
static assets. Nothing is rebuilt automatically: when content changes in D1 (a
video, a person, a course), run a new build and deploy to publish it.

## Static

Every content route sets `export const prerender = true`: home, `/watch/<slug>`,
`/shows/<id>`, `/people/<id>`, `/technology/<id>`, `/news/*`, `/courses/*`,
`/learning-paths/*`, `/adrs/*`, `/read/*`, `/series/*`, `/supporters`,
`/changelog`, feeds, sitemaps and `llms*.txt`. Dynamic routes list their pages in
`getStaticPaths()` from the live collections.

Consequences of "as of the last build":

- Scheduled content (future `publishedAt`) appears only on the first build after
  its publication time.
- An upcoming live stream's page is built with the live gate mounted; the gate
  polls `/api/studio/live-state` in the browser, so going live works without a
  rebuild. After the stream, rebuild to turn the page into the recording page.
- `setContentCache()` and `disableContentCache()` do nothing for prerendered
  routes (there is no CDN tag to purge).

## Still runtime (Worker)

- Per-visitor fragments are server islands (`server:defer`): header user menu,
  `NewsletterCTA`, `ContinueWatchingRail`, reactions, course sign-up.
- The player resolves sign-in state and the saved position itself with
  `GET /api/watch-position?videoId=` (401 when anonymous).
- `/api/*` (auth, actions, comments, games, analytics capture, search, webhooks),
  `/search`, `/watch` and `/read` listings (query-string filters and pages),
  `/home`, `/settings`, `/analytics`, `/internal`, `/games/*`, partnership forms,
  the Klustered show extension pages (`/shows/<id>/<page>`), and the cron triggers.

## Previews

Static files skip the Worker, so `scripts/wrangler-deploy.ts` appends
`X-Robots-Tag: noindex, nofollow` to the preview's `_headers` (only for
`versions upload`, never for production deploys).
