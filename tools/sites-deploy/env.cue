package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
	klustered_dev "github.com/rawkode-academy/rawkode-academy/projects/klustered.dev:cuenv"
	identity "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/identity:cuenv"
	rawkode_link "github.com/rawkode-academy/rawkode-academy/projects/rawkode.link:cuenv"
	rawkode_news "github.com/rawkode-academy/rawkode-academy/projects/rawkode.news:cuenv"
	rawkode_studio "github.com/rawkode-academy/rawkode-academy/projects/rawkode.studio:cuenv"
)

schema.#Project

name:        "rawkode-academy-sites-deploy"
displayName: "Sites deploy"

// Production deploy pipelines on Tartan for standalone Worker and
// Astro-on-Workers sites (`rawkode-link`, `klustered-dev`, `rawkode-studio`,
// `identity`, `rawkode-news`, and `rawkode-dev`). Lives outside projects/rawkode.academy/
// because projects/rawkode.academy/env.cue binds 1Password references in
// `environment: production`, which Tartan jobs cannot read; Tartan deploy
// tasks read Infisical with their own token instead (deploys.#Worker).
//
// `rawkode-link`, `klustered-dev`, `rawkode-studio`, and `rawkode-news` run on
// pushes to `main` and manual dispatch in `production`, replacing their retired
// GitHub Actions workflows. `identity`, `rawkode-dev`, and `identity-diagnose`
// remain manual-only trials (`when: manual: true`) while their GitHub Actions
// workflows remain active.
//
// Services:
//  - `rawkode-link`: projects/rawkode.link (`bun x cf deploy --no-provision`).
//  - `klustered-dev`: projects/klustered.dev (strips the GitHub `nix shell`
//    wrapper from `build` and `deploy.main`).
//  - `rawkode-studio`: projects/rawkode.studio (strips the GitHub `nix shell`
//    wrapper across `check`, `test`, `build`, `deploy:dry-run`, `migrate`, and
//    `deploy`, installing `notifications` via ALSO_INSTALL and linking the root
//    workspace `--filter=rawkodeacademy` for `@types/node`).
//  - `identity`: projects/rawkode.academy/identity (runs the `build`,
//    `migrations.remote`, and `deploy` args with `bun` directly instead of the
//    local NixOS `identity-bun` wrapper, because Tartan already activates the
//    root flake.nix devShell with bun and nodejs_24).
//  - `rawkode-news`: projects/rawkode.news (strips the GitHub `nix shell`
//    wrapper from `build` and `deploy.main` — Worker `rawkode-news`, custom
//    domain `rawkode.news`, KV `SESSION` `43609d841c1f451481ffe836b3979eb9`,
//    D1 `DB` `rawkode-news` / `e0b5fca4-c343-47ef-a6e6-aa9be75753ea`, no
//    automatic D1 migrations in `deploy.main`; installs `projects/rawkode.studio`
//    via ALSO_INSTALL so `@astrojs/check` pairs with `typescript@5.9.3`).
//  - `rawkode-dev`: projects/rawkode.dev (mirrors `projects/rawkode.dev/env.cue`
//    and `tools/academy-service-checks/sites/dev.sh` without importing
//    `projects/rawkode.dev:cuenv`; exports Node's `libstdc++.so.6` dir on
//    `LD_LIBRARY_PATH` for `sharp`, sets `FONTCONFIG_FILE` with `RedHatText.ttf`
//    for `scripts/generate-og.mjs`, sets `NODE_OPTIONS=--dns-result-order=ipv4first`,
//    runs `bun run build`, applies `ALTERAN_DB` migrations with explicit
//    `--config wrangler.jsonc`, deploys via `bun run deploy`, and verifies
//    `/health` and `/.well-known/did.json` via `scripts/verify.ts`).
//  - `identity-diagnose`: manual-only read-only diagnostic trial for
//    projects/rawkode.academy/identity (runs the 6 read-only D1 queries from
//    `scripts/diagnose-operator.sh` via `bun x wrangler d1 execute identity
//    --remote --json` directly without the local NixOS wrapper; only opaque
//    IDs, provider names, GitHub numeric ID `145816`, roles, and timestamps
//    are printed).
//
// Rollback:
//  - For active pipelines (`rawkode-link`, `klustered-dev`, `rawkode-studio`,
//    and `rawkode-news`), roll back the Worker with `bun x wrangler rollback`
//    from the project directory with CLOUDFLARE_ACCOUNT_ID and
//    CLOUDFLARE_API_TOKEN set, or `git revert` the cutover commit and run a
//    manual GitHub deploy.
//  - For trial pipelines (`identity` and `rawkode-dev`), re-run their active
//    GitHub Actions `*-default.yml` workflow prior to cutover, or roll back the
//    Worker with `bun x wrangler rollback` from the project directory.
//  - `identity-diagnose` is read-only and requires no rollback;
//    `rawkode-academy-identity-diagnose.yml` remains active prior to cutover.
//  - D1 migrations in `rawkode-studio` (`rawkode-academy-studio`),
//    `identity` (`identity`), and `rawkode-dev` (`ALTERAN_DB`) are
//    forward-only; rolling back Worker code does not revert applied schema or
//    data migrations.

let _t = tasks

// Deployed by Tartan: credentials come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true

env: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	environment: production: deploys.#Worker
}

ci: pipelines: {
	"rawkode-link": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."rawkode-link"]
	}
	"klustered-dev": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."klustered-dev"]
	}
	"rawkode-studio": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."rawkode-studio"]
	}
	identity: {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t.identity]
	}
	"rawkode-news": {
		providers:   ["tartan"]
		environment: "production"
		when: {
			branch:        ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t."rawkode-news"]
	}
	"rawkode-dev": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no deploy.
		when: manual: true
		tasks: [_t."rawkode-dev"]
	}
	"identity-diagnose": {
		providers:   ["tartan"]
		environment: "production"
		// Manual only for the trial: landing this change starts no run.
		when: manual: true
		tasks: [_t."identity-diagnose"]
	}
}

tasks: [string]: hermetic: false

let _nixPrefix = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "

let _commonInputs = list.Concat([deploys.#WorkspaceFiles, [
	"cue.mod/module.cue",
	"env.cue",
	"infrastructure/deploys/deploys.cue",
	"tools/sites-deploy/env.cue",
]])

let _workerEnv = {
	WRANGLER_SEND_METRICS:                 "false"
	WRANGLER_LOAD_DOT_ENV:                 "false"
	CLOUDFLARE_LOAD_DEV_VARS_FROM_DOT_ENV: "false"
	CLOUDFLARE_CF_FETCH_ENABLED:           "false"
}

let _astroWorkerEnv = _workerEnv & {
	ASTRO_TELEMETRY_DISABLED: "1"
	NODE_OPTIONS:             "--dns-result-order=ipv4first"
}

// Unify against each project's own deploy task definitions so command or
// wrapper changes in those env.cue files fail `cue vet`.
let _rawkodeLinkDeploy = rawkode_link.tasks.deploy & {
	command: "bun"
	args:    ["x", "cf", "deploy", "--no-provision"]
}
let _rawkodeLinkDeployCmd = strings.Join(list.Concat([[_rawkodeLinkDeploy.command], _rawkodeLinkDeploy.args]), " ")

let _klusteredBuild = klustered_dev.tasks.build & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _klusteredDeploy = klustered_dev.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _klusteredCmd = strings.Join([
	strings.TrimPrefix(_klusteredBuild.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_klusteredDeploy.args[1], _nixPrefix) & !~"nix shell",
], " && ")

let _studioCheck = rawkode_studio.tasks.check & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioTest = rawkode_studio.tasks.test & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioBuild = rawkode_studio.tasks.build & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioDryRun = rawkode_studio.tasks.deploy."dry-run" & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioMigrate = rawkode_studio.tasks.migrations.remote & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioDeploy = rawkode_studio.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _studioCmd = strings.Join([
	strings.TrimPrefix(_studioCheck.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioTest.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioBuild.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioDryRun.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioMigrate.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_studioDeploy.args[1], _nixPrefix) & !~"nix shell",
], " && ")

// `identity/env.cue` invokes `identity-bun`, a local NixOS flake wrapper; on
// Tartan the root flake.nix devShell already provides bun and nodejs_24.
let _identityBuild = identity.tasks.build & {
	command: "identity-bun"
	args:    ["run", "build"]
}
let _identityMigrate = identity.tasks.migrations.remote & {
	command: "identity-bun"
	args:    ["x", "wrangler", "d1", "migrations", "apply", "identity", "--remote"]
}
let _identityDeploy = identity.tasks.deploy & {
	command: "identity-bun"
	args:    ["x", "wrangler", "deploy"]
}
let _identityCmd = strings.Join([
	strings.Join(list.Concat([["bun"], _identityBuild.args]), " "),
	strings.Join(list.Concat([["bun"], _identityMigrate.args]), " "),
	strings.Join(list.Concat([["bun"], _identityDeploy.args]), " "),
], " && ")

// `projects/rawkode.academy/identity/scripts/diagnose-operator.sh` invokes
// the local NixOS flake wrapper; on Tartan the root flake.nix devShell
// supplies bun directly. Unify against `identity.tasks.diagnose` so changes
// to the task entrypoint fail `cue vet`.
let _identityDiagnose = identity.tasks.diagnose & {
	command: "bash"
	args:    ["scripts/diagnose-operator.sh"]
}

let _identityDiagnoseScript = #"""
	q() { echo "== $1"; bun x wrangler d1 execute identity --remote --json --command "$2"; }
	q "accounts per provider (id type, lengths)" \
		"SELECT provider_id, typeof(account_id) AS id_type, count(*) AS n, min(length(account_id)) AS min_len, max(length(account_id)) AS max_len FROM account GROUP BY provider_id, typeof(account_id)"
	q "accounts for GitHub 145816" \
		"SELECT user_id, provider_id, account_id, typeof(account_id) AS id_type FROM account WHERE account_id IN ('145816', 145816) OR account_id LIKE '%145816%'"
	q "rawkode-tools-mcp access assignments" \
		"SELECT user_id, role, reason, expires_at, created_at FROM access_assignment WHERE client_id = 'rawkode-tools-mcp'"
	q "recent rawkode-tools-mcp tokens" \
		"SELECT user_id, scopes, created_at FROM oauth_access_token WHERE client_id = 'rawkode-tools-mcp' ORDER BY created_at DESC LIMIT 5"
	q "recent rawkode-tools-mcp consents" \
		"SELECT user_id, scopes, consent_given, created_at FROM oauth_consent WHERE client_id = 'rawkode-tools-mcp' ORDER BY created_at DESC LIMIT 5"
	q "applied migrations (last 3)" \
		"SELECT name, applied_at FROM d1_migrations ORDER BY id DESC LIMIT 3"
	"""#

let _newsBuild = rawkode_news.tasks.build & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _newsDeploy = rawkode_news.tasks.deploy.main & {
	command: "sh"
	args:    ["-lc", strings.HasPrefix(_nixPrefix)]
}
let _newsCmd = strings.Join([
	strings.TrimPrefix(_newsBuild.args[1], _nixPrefix) & !~"nix shell",
	strings.TrimPrefix(_newsDeploy.args[1], _nixPrefix) & !~"nix shell",
], " && ")

// `projects/rawkode.dev:cuenv` is not imported here because its
// `infrastructure.cue` imports gitignored Terraform provider schemas.
// Commands mirror `projects/rawkode.dev/env.cue` and
// `tools/academy-service-checks/sites/dev.sh`; explicit `--config wrangler.jsonc`
// prevents Wrangler from following `.wrangler/deploy/config.json` after build.
let _rawkodeDevCmd = strings.Join([
	"env -u CLOUDFLARE_API_TOKEN bun run build",
	"bun x wrangler d1 migrations apply ALTERAN_DB --remote --config wrangler.jsonc",
	"bun run deploy",
	"env -u CLOUDFLARE_API_TOKEN bun run scripts/verify.ts",
], " && ")

let _rawkodeDevScript = #"""
	root=$(git rev-parse --show-toplevel)
	work=$(mktemp -d)
	trap 'rm -rf -- "$work"' EXIT
	# Sharp loads libstdc++ through Bun. The Linux pilot ships Node's pinned
	# library without a system copy or default fonts for SVG text.
	if [ "$(uname -s)" = Linux ]; then
		cxx=$(node -p 'process.report.getReport().sharedObjects.find(p => p.endsWith("/libstdc++.so.6")) ?? ""')
		if [ -n "$cxx" ]; then
			export LD_LIBRARY_PATH="${cxx%/*}${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
		fi
	fi
	mkdir -m 700 "$work/fonts" "$work/cache"
	cp "$root/projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf" "$work/fonts/"
	export XDG_CACHE_HOME="$work/cache"
	export FONTCONFIG_FILE="$work/fonts.conf"
	printf '%s\n' '<fontconfig><dir prefix="relative">fonts</dir><cachedir prefix="xdg">fontconfig</cachedir></fontconfig>' >"$FONTCONFIG_FILE"
	sh -ec "$1"
	"""#

let _rawkodeLinkInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.link/cloudflare.config.ts",
		"projects/rawkode.link/env.cue",
		"projects/rawkode.link/package.json",
		"projects/rawkode.link/src/**",
		"projects/rawkode.link/tsconfig.json",
	]])
}

let _klusteredInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/klustered.dev/astro.config.mjs",
		"projects/klustered.dev/env.cue",
		"projects/klustered.dev/package.json",
		"projects/klustered.dev/public/**",
		"projects/klustered.dev/src/**",
		"projects/klustered.dev/tsconfig.json",
		"projects/klustered.dev/uno.config.ts",
		"projects/klustered.dev/wrangler.jsonc",
	]])
}

let _studioInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/platform/notifications/package.json",
		"projects/rawkode.academy/platform/notifications/src/**",
		"projects/rawkode.studio/astro.config.mts",
		"projects/rawkode.studio/data-model/**",
		"projects/rawkode.studio/env.cue",
		"projects/rawkode.studio/package.json",
		"projects/rawkode.studio/scripts/**",
		"projects/rawkode.studio/src/**",
		"projects/rawkode.studio/tsconfig.json",
		"projects/rawkode.studio/vite.config.ts",
		"projects/rawkode.studio/wrangler.jsonc",
	]])
}

let _identityInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/identity/astro.config.mjs",
		"projects/rawkode.academy/identity/drizzle.config.ts",
		"projects/rawkode.academy/identity/env.cue",
		"projects/rawkode.academy/identity/migrations/**",
		"projects/rawkode.academy/identity/package.json",
		"projects/rawkode.academy/identity/public/**",
		"projects/rawkode.academy/identity/src/**",
		"projects/rawkode.academy/identity/tsconfig.json",
		"projects/rawkode.academy/identity/worker-configuration.d.ts",
		"projects/rawkode.academy/identity/wrangler.jsonc",
	]])
}

let _newsInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.news/astro.config.ts",
		"projects/rawkode.news/components.json",
		"projects/rawkode.news/drizzle.config.ts",
		"projects/rawkode.news/drizzle/**",
		"projects/rawkode.news/env.cue",
		"projects/rawkode.news/package.json",
		"projects/rawkode.news/public/**",
		"projects/rawkode.news/src/**",
		"projects/rawkode.news/tsconfig.json",
		"projects/rawkode.news/worker-configuration.d.ts",
		"projects/rawkode.news/wrangler.jsonc",
	]])
}

let _rawkodeDevInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf",
		"projects/rawkode.dev/astro.config.mjs",
		"projects/rawkode.dev/env.cue",
		"projects/rawkode.dev/ids.cue",
		"projects/rawkode.dev/infrastructure.cue",
		"projects/rawkode.dev/package.json",
		"projects/rawkode.dev/panda.config.ts",
		"projects/rawkode.dev/patches/**",
		"projects/rawkode.dev/postcss.config.cjs",
		"projects/rawkode.dev/public/**",
		"projects/rawkode.dev/scripts/generate-og.mjs",
		"projects/rawkode.dev/scripts/verify.ts",
		"projects/rawkode.dev/src/**",
		"projects/rawkode.dev/tsconfig.json",
		"projects/rawkode.dev/wrangler.cue",
	]])
}

let _identityDiagnoseInputs = schema.#ModuleFiles & {
	paths: list.Concat([_commonInputs, [
		"projects/rawkode.academy/identity/env.cue",
		"projects/rawkode.academy/identity/package.json",
		"projects/rawkode.academy/identity/\(_identityDiagnose.args[0])",
		"projects/rawkode.academy/identity/wrangler.jsonc",
	]])
}

tasks: {
	"rawkode-link": schema.#Task & {
		description: "Deploy rawkode.link to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.link"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"rawkode-link",
			_rawkodeLinkDeployCmd,
		]
		env:    _workerEnv
		inputs: [_rawkodeLinkInputs]
	}

	"klustered-dev": schema.#Task & {
		description: "Build and deploy klustered.dev to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/klustered.dev"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"klustered-dev",
			_klusteredCmd,
		]
		env:    _astroWorkerEnv
		inputs: [_klusteredInputs]
	}

	"rawkode-studio": schema.#Task & {
		description: "Check, test, build, migrate, and deploy rawkode.studio to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.studio"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec '
					root=$(git rev-parse --show-toplevel)
					# Studio tests reference @types/node from the root workspace package.json;
					# link the root workspace alongside studio and notifications (matching
					# tools/academy-service-checks/sites/workspace.sh) without altering
					# infrastructure/deploys/in-workspace.sh for unrelated deploy pipelines.
					(cd "$root" && env -u CLOUDFLARE_API_TOKEN bun install --frozen-lockfile --ignore-scripts --filter=rawkodeacademy)
					exec sh -ec "$1"
				' rawkode-studio "$1"
				""",
			"rawkode-studio",
			_studioCmd,
		]
		env: _astroWorkerEnv & {
			ALSO_INSTALL: "projects/rawkode.academy/platform/notifications"
		}
		inputs: [_studioInputs]
	}

	identity: schema.#Task & {
		description: "Build, migrate, and deploy rawkode.academy identity to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/identity"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"identity",
			_identityCmd,
		]
		env:    _astroWorkerEnv
		inputs: [_identityInputs]
	}

	"rawkode-news": schema.#Task & {
		description: "Build and deploy rawkode.news to Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.news"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -ec "$1"
				""",
			"rawkode-news",
			_newsCmd,
		]
		env: _astroWorkerEnv & {
			// `projects/rawkode.news` declares typescript@^6.0.2 without listing
			// `"bun"` in `tsconfig.json`'s `compilerOptions.types`. Installing
			// `projects/rawkode.studio` alongside it links the hoisted
			// `@astrojs/check` peer against `typescript@5.9.3` (matching GitHub
			// Actions' full workspace install and sites/workspace.sh), so
			// `astro check` resolves `@types/bun` for `bun:test` imports.
			ALSO_INSTALL: "projects/rawkode.studio"
		}
		inputs: [_newsInputs]
	}

	"rawkode-dev": schema.#Task & {
		description: "Build, migrate, deploy, and verify rawkode.dev on Cloudflare Workers"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.dev"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -euc "$1" rawkode-dev "$2"
				""",
			"rawkode-dev",
			_rawkodeDevScript,
			_rawkodeDevCmd,
		]
		env:    _astroWorkerEnv
		inputs: [_rawkodeDevInputs]
	}

	"identity-diagnose": schema.#Task & {
		description: "Run read-only production operator diagnostics against the identity D1 database"
		command:     "sh"
		args: [
			"-euc",
			"""
				root=$(git rev-parse --show-toplevel)
				cd "$root/projects/rawkode.academy/identity"
				exec sh "$root/infrastructure/deploys/in-workspace.sh" sh -euc "$1"
				""",
			"identity-diagnose",
			_identityDiagnoseScript,
		]
		env:    _workerEnv
		inputs: [_identityDiagnoseInputs]
	}
}
