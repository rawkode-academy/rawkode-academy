## Context

Source snapshot for `content` at `cf7fec96fddcd92c5b5d90cafdc97c8854d676fc`. The evidence below describes the checkout, without a production check.

## Decisions

### Check the whole collection before filtering

The website loader walks Markdown and MDX in sorted order. It strips the extension and a trailing /index, then requires a single lowercase alphanumeric or hyphen slug beginning with a letter or digit. It validates strict frontmatter and rich text, collects image references, resolves local files and parses again with asset information. The output directory for that collection is recreated. Resolved paths must stay within their source collection. Remote covers require explicit dimensions. Errors name the file.

### Keep planned parts distinct from published articles

A series has a title, description, optional cover, introduction and optional ordered list of planned titles. The loader checks the series ID even on drafts. The website groups eligible articles in numeric file-name order and lists only series with a published part. A planned title has no corresponding article route on its own. The current MCP series has numbered sources from 0 through 14 and no remaining planned-title list. The host screenshot is local to part 12.

## Operational limits and recovery

Changes go through repository review and a website build. Draft and future publication filters do not provide confidentiality for a file in Git. Correct invalid frontmatter, references or paths and rebuild to recreate derived assets. The README associates the howto flag with structured data. The schema accepts the flag, but the current article page has no corresponding HowTo emitter. A general SEO test also flags one 176-character description. That length check is separate from the nonempty frontmatter constraint.

## Evidence

- [`README.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/README.md)
- [`articles/0-what-is-mcp/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/0-what-is-mcp/index.mdx)
- [`articles/1-tools/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/1-tools/index.mdx)
- [`articles/2-resources/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/2-resources/index.mdx)
- [`articles/12-mcp-apps/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/12-mcp-apps/index.mdx)
- [`articles/14-login-without-a-person/index.mdx`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/articles/14-login-without-a-person/index.mdx)
- [`series/understanding-mcp.md`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/content/series/understanding-mcp.md)
- [`/projects/rawkode.academy/website/src/lib/articles/source.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/lib/articles/source.ts)
- [`/projects/rawkode.academy/website/src/lib/articles/loader.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/lib/articles/loader.ts)
- [`/projects/rawkode.academy/website/src/lib/live-content/articles.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/lib/live-content/articles.ts)
- [`/projects/rawkode.academy/website/src/content.config.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/content.config.ts)
- [`/projects/rawkode.academy/website/src/pages/read/[...slug].astro`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/pages/read/%5B...slug%5D.astro)
- [`/projects/rawkode.academy/website/src/tests/articles-source.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/tests/articles-source.test.ts)
- [`/projects/rawkode.academy/website/src/tests/academy-authored-content.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/tests/academy-authored-content.test.ts)
- [`/projects/rawkode.academy/website/src/tests/route-publication.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/tests/route-publication.test.ts)
- [`/projects/rawkode.academy/website/src/tests/seo-m3-editorial-watch.test.ts`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/src/tests/seo-m3-editorial-watch.test.ts)
- [`/projects/rawkode.academy/website/env.cue`](https://code.rawkode.dev/rawkode-academy/monorepo/-/blob/cf7fec96fddcd92c5b5d90cafdc97c8854d676fc/projects/rawkode.academy/website/env.cue)
