# CLAUDE.md - Rawkode Academy Project

This is the main Rawkode Academy project containing the website, API gateway, and platform microservices.

## Project Structure

```
rawkode.academy/
├── api/              # GraphQL Hive Gateway
├── platform/         # Microservices (see platform/CLAUDE.md)
├── website/          # Astro website (see website/CLAUDE.md)
└── generators/       # Service scaffolding tools
```

## Environment Setup

Most directories have an `env.cue` file. Use `cuenv` for task execution:

```bash
cuenv task install    # Install dependencies
cuenv task dev        # Start development
cuenv task deploy     # Deploy services
```

## Platform Services

Services follow a CQRS pattern with read/write separation. Each service lives in `platform/<service>/` with:
- `data-model/` - Drizzle schema and migrations
- `read-model/` - GraphQL subgraph (Pothos + Yoga)
- `write-model/` - Cloudflare Workflows

**All new services must use Cloudflare D1** (not Turso/LibSQL).

See `platform/CLAUDE.md` for the comprehensive microservices guide including:
- Creating new services with projen
- GraphQL federation patterns
- Cloudflare Workflows
- Database migrations

## Website

The website uses Astro 7 with React/Vue islands, rendered on demand (SSR) on Cloudflare Workers. Content comes from the API gateway through Astro live collections (`src/lib/live-content`), cached in KV and at the CDN; writers purge it with `POST /api/cache/invalidate` (bearer `CACHE_INVALIDATION_TOKEN`) using entity tags such as `videos:<id>`. See `website/docs/live-content.md`. Articles are the exception: they are Markdown/MDX files in the repository's `content/articles`, loaded by a build-time collection (`src/content.config.ts`, `src/lib/articles`) and prerendered at `/read/<slug>`.

See `website/CLAUDE.md` for:
- Design system (Panda CSS recipes, shared primitives)
- Development workflow

## Quick Commands

### Website
```bash
cd website
cuenv task dev        # Start Astro dev server
cuenv task build      # Build for production
bun run storybook     # Component development
```

### Platform Service
```bash
cd platform/<service>
bun x cf dev -m read-model             # Local development (-m picks read-model, write-model or http)
bunx drizzle-kit generate              # Generate migrations
bun x wrangler d1 migrations apply DB --local --config ./data-model/wrangler.jsonc   # Apply migrations (still Wrangler)
bun x cf deploy -m read-model          # Deploy (generated cloudflare.config.ts)
```

## Observability

All Cloudflare Workers must configure observability for Grafana. Platform services get this from the generated `cloudflare.config.ts`; hand-written configs add:

```ts
observability: {
  traces: { enabled: true, destinations: ["grafana-traces"] },
  logs: { enabled: true, destinations: ["grafana-logs"] },
},
```

Workers that need analytics should also add the ANALYTICS service binding:

```ts
env: {
  ANALYTICS: { type: "worker", worker: "rawkode-tools-observability-collector" },
},
```

## Related Documentation

- `platform/CLAUDE.md` - GraphQL microservices architecture
- `website/CLAUDE.md` - Design system and components
