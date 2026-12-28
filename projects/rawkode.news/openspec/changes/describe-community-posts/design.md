## Context

Source snapshot for `projects/rawkode.news` at `adb70e3fe8d0993ad0c657515db5ab07f41b2a32`. The evidence below describes the checkout, without a production check.

## Decisions

### Serve public feeds and item representations

The root uses the new feed, ten posts per page and recognised tag filters. Core feeds are news, show, ask and rka. The server orders posts newest first and comments oldest first. A positive ai/html Accept entry rewrites an item URL to the post API. That API validates CUIDs and returns JSON by default or an escaped article document with tags and source for ai/html. The discussion renderer escapes user HTML before Markdown rendering. The search index requires two normalised characters and caps results at 40, prioritising title matches, then using recency to break ties. Successful searches carry a 60-second public cache policy.

### Require the correct principal for each command

The OIDC callback uses a PKCE verifier and stores a seven-day session in SESSION KV. Unreadable middleware session data can leave a visitor anonymous. Actions reload the session and permissions. Anyone signed in with a usable profile can submit ordinary posts and comments. D1 role membership gates RKA and administrative actions. Operator functions include managing optional tags, managing feed sources and reviewing candidates. Core tag slugs are reserved. Core tags cannot be edited or deleted. A referenced optional tag cannot be deleted.

### Persist posts, tags and comments in D1

Six Drizzle migrations include the move from category to tag relations and the core tag seed. The command validates known slugs, one mandatory tag and up to four optional tags. Limits include 240 characters for a post title, 2,048 for its URL, 20,000 for the body and 8,000 for a comment. The separate public link-preview endpoint accepts HTTP or HTTPS and returns no-store title data or a mapped error. Its outbound request is distinct from publishing.

### Merge findings by normalised URL

An admin can preview a source, enable or disable it and initiate a pull. RSS supports alternate-feed discovery and Atom. Bluesky prefers embedded links and skips reposts. The pull walks enabled sources and records counts, time and success or failure. HTTP and HTTPS URLs are normalised, tracking parameters removed, remaining query entries sorted and unnecessary trailing slashes stripped. Candidate identity is the resulting URL. A mention is keyed by source and source-item URL.

### Require an editorial action

New records enter pending review. Pulling an existing candidate refreshes fields and source information without resetting its review state. Publication checks for matching posts, including older URLs with tracking parameters, then creates a news post and stores its association. Dismissal is separate. Removing a source can update the last source of a multi-source candidate or delete unconverted candidates that have no remaining mentions. Converted records survive with cleared source details.

## Operational limits and recovery

Post and tag-link inserts are separate writes. Comment creation and the count increment are also separate. Inspect persisted rows after a partial failure before replaying a submission. Invalid post IDs produce 400 and unknown valid ones 404. Authentication and admin errors map to 401 and 403. Local QA passed on the Astro runtime using matching local D1 state. Wrangler 4.174.0 rejected the generated Worker's legacy_env field. Wrangler 4.96.0 served it with the same local persistence directory used for migrations. Production and authenticated moderator flows were not exercised.

Inspect each source's last pull status, message and count. A failing pull can leave earlier records committed and later sources still run. A conversion interrupted between creation and status update can leave a post that prevents another publication attempt. Reconcile the post link before retrying. Parser tests used local inputs. No external sources were polled for this review.

## Evidence

- [`AGENTS.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/AGENTS.md)
- [`package.json`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/package.json)
- [`astro.config.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/astro.config.ts)
- [`wrangler.jsonc`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/wrangler.jsonc)
- [`src/middleware.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/middleware.ts)
- [`src/core/auth.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/core/auth.ts)
- [`src/pages/api/auth/callback.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/pages/api/auth/callback.ts)
- [`src/core/permissions.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/core/permissions.ts)
- [`src/actions/shared.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/actions/shared.ts)
- [`src/actions/posts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/actions/posts.ts)
- [`src/actions/tags.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/actions/tags.ts)
- [`src/db/schema.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/db/schema.ts)
- [`src/domains/posts/server/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/posts/server/index.ts)
- [`src/domains/tags/model.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/tags/model.ts)
- [`src/domains/tags/server/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/tags/server/index.ts)
- [`src/shared/input-limits.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/shared/input-limits.ts)
- [`src/shared/content-negotiation.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/shared/content-negotiation.ts)
- [`src/shared/markdown.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/shared/markdown.ts)
- [`src/shared/ids.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/shared/ids.ts)
- [`src/pages/index.astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/pages/index.astro)
- [`src/pages/api/posts/[id].ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/pages/api/posts/%5Bid%5D.ts)
- [`src/pages/api/search-index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/pages/api/search-index.ts)
- [`src/pages/api/link-preview.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/pages/api/link-preview.ts)
- [`src/server/link-preview.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/server/link-preview.ts)
- [`drizzle/0003_absent_husk.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/drizzle/0003_absent_husk.sql)
- [`drizzle/0005_seed-core-tags.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/drizzle/0005_seed-core-tags.sql)
- [`scripts/qa/headless-qa.mjs`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/scripts/qa/headless-qa.mjs)
- [`src/actions/news-ingest.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/actions/news-ingest.ts)
- [`src/domains/news-ingest/contracts.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/contracts.ts)
- [`src/domains/news-ingest/input-limits.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/input-limits.ts)
- [`src/domains/news-ingest/server/index.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/index.ts)
- [`src/domains/news-ingest/server/bluesky.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/bluesky.ts)
- [`src/domains/news-ingest/server/rss.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/rss.ts)
- [`src/domains/news-ingest/server/post-match.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/post-match.ts)
- [`src/shared/urls/normalization.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/shared/urls/normalization.ts)
- [`src/domains/news-ingest/server/bluesky.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/bluesky.test.ts)
- [`src/domains/news-ingest/server/rss.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/rss.test.ts)
- [`src/domains/news-ingest/server/post-match.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/domains/news-ingest/server/post-match.test.ts)
- [`src/shared/urls/normalization.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/src/shared/urls/normalization.test.ts)
- [`drizzle/0004_round_christian_walker.sql`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/drizzle/0004_round_christian_walker.sql)
- [`env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/adb70e3fe8d0993ad0c657515db5ab07f41b2a32/projects/rawkode.news/env.cue)
