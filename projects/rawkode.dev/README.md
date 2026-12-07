# rawkode.dev

Astro site for `rawkode.dev`, deployed to Cloudflare Workers with Alteran PDS routes.

## Commands

Run commands from this directory.

| Command | Action |
| :-- | :-- |
| `bun install` | Install dependencies (run from the repository root; the Bun workspace includes this project) |
| `bun run dev` | Generate Panda CSS and start Astro at `localhost:4321` |
| `bun run build` | Generate assets and build the Worker output in `dist/` |
| `bun run preview` | Preview the production build locally |
| `bun x wrangler <args>` | Run Wrangler |
| `cuenv -e production task plan` | List pending production D1 migrations and dry-run the Worker upload |
| `cuenv -e production task deploy` | Apply D1 migrations, then deploy the Worker |
| `cuenv -e production task verify` | Deploy, then check `/health` and `#atproto_kem` in `/.well-known/did.json` |
| `cuenv infrastructure plan` | Plan the KEM key and its Secrets Store secret |

Alteran is the npm package `@alteran-social/astro`, declared in `package.json`. Bun installs it into `node_modules` so Astro can inject file-backed routes and Wrangler can read the packaged migrations.

## Production

`wrangler.jsonc` is the source of truth for the `rawkode-dev` Worker, its bindings, and its every-minute Cron Trigger, which drives Alteran's `scheduled()` handler for ATProto Spaces retries and maintenance. Pushes to `main` run `verify`, which runs `migrate` and `deploy` first, through `.github/workflows/rawkode-dev-default.yml`. Pull requests get an infrastructure plan, not a build.

- `infrastructure.cue` generates the key behind `did:web:rawkode.dev#atproto_kem` (32 bytes from `random_id`) and stores it as `rawkode-dev-repo-kem-key` in the account's Cloudflare Secrets Store. Pull requests get a plan comment and pushes to `main` apply, through the generated `rawkode-dev-infrastructure-*` workflows. The cuenv state in the `cuenv-state` R2 bucket is the only readable copy of the key.
- `wrangler.jsonc` binds that secret as `REPO_KEM_KEY` through `secrets_store_secrets`. It is the P-256 private scalar as 64 hex characters. Replacing it rotates that key and invalidates in-flight ATProto Spaces credentials.
- `migrate` applies Alteran's D1 migrations from `node_modules/@alteran-social/astro/migrations` to `rawkode-dev-pds`. Wrangler records applied migrations in `d1_migrations`, so it only runs new ones.
- Other Worker secrets (`REPO_SIGNING_KEY` and the rest) were set with `wrangler secret put`. Deploys keep them.
