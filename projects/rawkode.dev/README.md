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

`wrangler.jsonc` is the source of truth for the `rawkode-dev` Worker, its bindings, and its every-minute Cron Trigger, which drives Alteran's `scheduled()` handler for ATProto Spaces retries and maintenance. Pushes to `main` run `verify`, which runs `migrate` and `deploy` first, through `.github/workflows/rawkode-dev-default.yml`. Pull requests get a Worker Preview through `.github/workflows/rawkode-dev-pullrequest.yml` (see below).

- `infrastructure.cue` generates the key behind `did:web:rawkode.dev#atproto_kem` (32 bytes from `random_id`) and stores it as `rawkode-dev-repo-kem-key` in the account's Cloudflare Secrets Store. Pull requests get a plan comment and pushes to `main` apply, through the generated `rawkode-dev-infrastructure-*` workflows. The cuenv state in the `cuenv-state` R2 bucket is the only readable copy of the key.
- `wrangler.jsonc` binds that secret as `REPO_KEM_KEY` through `secrets_store_secrets`. It is the P-256 private scalar as 64 hex characters. Replacing it rotates that key and invalidates in-flight ATProto Spaces credentials.
- `migrate` applies Alteran's D1 migrations from `node_modules/@alteran-social/astro/migrations` to `rawkode-dev-pds`. Wrangler records applied migrations in `d1_migrations`, so it only runs new ones.
- Other Worker secrets (`REPO_SIGNING_KEY` and the rest) were set with `wrangler secret put`. Deploys keep them.

## Pull request previews

- Previews deploy with the production Workers token from 1Password, like the website's, and log in to Infisical as `github-preview` (from `infrastructure/bootstrap`), which reads nothing. Every job of this project has to log in, because `infrastructure.cue` reads Infisical.
- Only pull requests from a branch of this repository, opened by an owner, member or collaborator, get a preview. `scripts/preview.sh` checks the pull request event and skips everyone else (forks, Dependabot) with a notice, so their run stays green. GitHub already gives forks no secrets; set Settings > Actions > "Require approval for all external contributors" so fork runs wait for you too.
- `previews.deploy` applies Alteran's migrations to the shared preview D1 database (`wrangler.preview-migrations.jsonc`), then runs `wrangler preview --name pr-<number>`. The `previews` block in `wrangler.jsonc` binds only preview resources (`rawkode-dev-pds-preview` D1 and R2, `rawkode-dev-session-preview` KV) and no secrets, so a preview can't touch the production PDS or sign as `did:web:rawkode.dev`.
- `.github/workflows/rawkode-dev-preview-cleanup.yml` (hand-written, because cuenv pipelines can't trigger on a closed pull request) deletes the preview when the pull request closes.
