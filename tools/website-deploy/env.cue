package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	website "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/website:cuenv"
)

schema.#Project

name:        "rawkode-academy-website-deploy"
displayName: "Website deploy"

// Production website deploy on Tartan, replacing GitHub Actions'
// rawkode-academy-website-default.yml. Runs as a project of its own because
// projects/rawkode.academy/website/env.cue retains the GitHub pull-request
// preview (which reads its secrets from 1Password, unavailable to Tartan jobs),
// while Tartan jobs read Infisical with their own token (deploys.#Secret).
//
// Push deploys (`deploy`) and scheduled daily rebuilds (`daily`) are separate
// pipelines sharing `tasks.deploy`: push deploys use Tartan's unaffected-skip
// gate, while `daily` has no branch trigger so unrelated pushes to `main`
// never overwrite its `/-/ci/checks` row with `passed_no_work` or auto-close a
// `scheduleIssues` failure issue.
//
// It runs website.tasks.deploy.main with the GitHub `nix shell nixpkgs#...`
// wrapper stripped via CUE unification, so the inner build/deploy command
// cannot drift. `scheduleIssues` in /tartan.cue opens, updates and closes an
// issue if a scheduled `daily` run fails; tools/website-deploy-monitor alerts
// if `daily` is missing, stale, failed, or skipped.
//
// Rollback:
//  1. From `projects/rawkode.academy/website` with CLOUDFLARE_ACCOUNT_ID and
//     CLOUDFLARE_API_TOKEN set, roll back to the known-good Tartan version:
//       bun x wrangler rollback b1de7bad-7c15-46c8-a516-1d96b1aaa1b6 --name rawkode-academy-website
//     Then purge the KV/edge cache (wrangler rollback does not clear it):
//       POST https://rawkode.academy/api/cache/invalidate
//       Authorization: Bearer $CACHE_INVALIDATION_TOKEN
//       {"all": true}
//  2. Or `git revert` the cutover commit (restoring
//     rawkode-academy-website-default.yml) and trigger a manual GitHub deploy.
//     Prerequisite: Tartan -> GitHub mirroring and GitHub production
//     secrets/OIDC must still be intact.

let _t = tasks

// Deployed by Tartan: the secrets come from Infisical, not 1Password. Each task
// names its own, so no other task holds them.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	GRAPHQL_ENDPOINT: "https://api.rawkode.academy/"
	// Production must require login (games read Astro.locals.user).
	DISABLE_GAME_AUTH:     false
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	deploy: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.deploy]
	}
	// Separate from `deploy` with no branch trigger so unrelated main pushes
	// never overwrite this pipeline's `/-/ci/checks` row with `passed_no_work`
	// or auto-close a `scheduleIssues` failure issue. Runs every day so content
	// changed in the API gateway reaches static pages within a day.
	daily: {
		providers:   ["tartan"]
		environment: "production"
		when: {
			scheduled: "17 5 * * *"
			manual:    true
		}
		tasks: [_t.deploy]
	}
}

tasks: [string]: hermetic: false

// What decides the site: articles and series are files compiled into it, the
// packages GitHub's website workflow also tracks, and everything else is read
// from the API gateway while it builds.
let _inputs = schema.#ModuleFiles & {
	paths: list.Concat([deploys.#WorkspaceFiles, [
		"content/articles/**",
		"content/series/**",
		"packages/design-system/**",
		"packages/guest-scope/**",
		"packages/rich-text/**",
		"packages/live-viewer/**",
		"tools/website-deploy/env.cue",
		"cue.mod/**",
		"env.cue",
		"projects/env.cue",
		"projects/rawkode.academy/env.cue",
		"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/**",
		"projects/rawkode.academy/games/secrets-of-kubernetes/constants/**",
		"projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard/**",
		"projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases/**",
		"projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/**",
		"projects/rawkode.academy/games/secrets-of-kubernetes/share-cards/**",
		"projects/rawkode.academy/platform/email-preferences/**",
		"projects/rawkode.academy/platform/notifications/**",
		"projects/rawkode.academy/website/astro.config.mts",
		"projects/rawkode.academy/website/env.cue",
		"projects/rawkode.academy/website/package.json",
		"projects/rawkode.academy/website/public/**",
		"projects/rawkode.academy/website/scripts/**",
		"projects/rawkode.academy/website/src/**",
		"projects/rawkode.academy/website/tsconfig.json",
		"projects/rawkode.academy/website/vitest.config.ts",
		"projects/rawkode.academy/website/worker-configuration.d.ts",
		"projects/rawkode.academy/website/wrangler.jsonc",
	]])
}

// The website's own build and deploy command with the GitHub Actions
// `nix shell nixpkgs#...` wrapper stripped via CUE unification constraints.
// On Tartan, `cuenv ci` already activates the root flake.nix devShell (bun 1.4.4,
// nodejs_24 v24.22.2), `flake:nixpkgs` is absent from runner flake registries
// (failed trial run_01mb6fzd8m1rzxdatxab36mx4e), and d2 is unused by the build.
// Any change to the wrapper or inner quoting in website/env.cue fails `cue vet`.
let _websiteDeployPrefix = "nix shell nixpkgs#bun nixpkgs#nodejs_24 nixpkgs#d2 -c sh -c '"
let _websiteDeploySuffix = "'"
let _websiteDeployRaw = website.tasks.deploy.main.args[1] & strings.HasPrefix(_websiteDeployPrefix) & strings.HasSuffix(_websiteDeploySuffix)
let _websiteDeployCmd = strings.TrimSuffix(strings.TrimPrefix(_websiteDeployRaw, _websiteDeployPrefix), _websiteDeploySuffix) & !~"'"

tasks: deploy: schema.#Task & {
	description: "Build the website, deploy it to production and purge the content caches"
	command:     "sh"
	// The website's own deploy command, run in its directory with the Bun
	// workspace installed.
	args: ["-euc", "cd \"$(git rev-parse --show-toplevel)/projects/rawkode.academy/website\" && exec sh ../../../infrastructure/deploys/in-workspace.sh sh -c \"$1\"", "website", _websiteDeployCmd]
	env: {
		// As the site checks do (tools/academy-service-checks/sites/dev.sh): Astro starts
		// Vite on localhost, and runners may have no external IPv6 address.
		NODE_OPTIONS: "--dns-result-order=ipv4first"
		// Neither the Astro telemetry nor Wrangler's platform proxy may phone home
		// from the build: their hosts are not allowed.
		ASTRO_TELEMETRY_DISABLED:    "1"
		CLOUDFLARE_CF_FETCH_ENABLED: "false"
		// Uploaded as Worker secrets by scripts/wrangler-deploy.ts, and used by it
		// to purge. The first is shared with video-updates.
		CACHE_INVALIDATION_TOKEN: deploys.#Secret & {#folder: "/projects/deploys", #name: "CACHE_INVALIDATION_TOKEN"}
		// Written by the observability collector's and the Turnstile infrastructure.
		BASIN_SQL_TOKEN:      deploys.#Secret & {#folder: "/projects/rawkode-academy/website", #name: "BASIN_SQL_TOKEN"}
		TURNSTILE_SITE_KEY:   deploys.#Secret & {#folder: "/projects/rawkode-academy/website", #name: "TURNSTILE_SITE_KEY"}
		TURNSTILE_SECRET_KEY: deploys.#Secret & {#folder: "/projects/rawkode-academy/website", #name: "TURNSTILE_SECRET_KEY"}
	}
	inputs: [_inputs]
}
