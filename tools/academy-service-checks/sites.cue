package cuenv

import (
	"list"
	"strings"

	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
	designProject "github.com/rawkode-academy/rawkode-academy/packages/design-system:cuenv"
	klusteredProject "github.com/rawkode-academy/rawkode-academy/projects/klustered.dev:cuenv"
	newsProject "github.com/rawkode-academy/rawkode-academy/projects/rawkode.news:cuenv"
	studioProject "github.com/rawkode-academy/rawkode-academy/projects/rawkode.studio:cuenv"
)

let _siteTasks = tasks

ci: pipelines: sites: {
	providers: ["tartan"]
	when: {
		branch:      ["main"]
		pullRequest: true
		manual:      true
	}
	continueOnError: true
	tasks:           [_siteTasks."site-design", _siteTasks."site-dev", _siteTasks."site-klustered", _siteTasks."site-news", _siteTasks."site-studio"]
}

// The website prerenders from the API gateway and fetches remote cover
// images, pre-rendered D2 SVGs, and English VTT captions (watch/[...slug].astro)
// from the content CDN, so it runs in the site-build environment (root
// tartan.cue): api.rawkode.academy and content.rawkode.academy, with no
// secrets. A failing build fails the run.
ci: pipelines: website: {
	providers:   ["tartan"]
	environment: "site-build"
	when: {
		branch:      ["main"]
		pullRequest: true
		manual:      true
	}
	tasks: [_siteTasks."site-website"]
}

// The root flake already supplies Bun and Node. Use the same package scripts
// the projects run, without resolving a second, unpinned nixpkgs channel.
// A changed project command outside this allowlist must be reviewed first.
let _prefix = "nix shell nixpkgs#bun nixpkgs#nodejs_24 -c "
let _devBuild = "bash \"$(git rev-parse --show-toplevel)/tools/academy-service-checks/sites/dev.sh\""
let _websiteBuild = "bash \"$(git rev-parse --show-toplevel)/tools/academy-service-checks/sites/website.sh\""
#SiteScript: _websiteBuild | _devBuild | "bun run check" | "bun run build" | "bun run test" | "bun run deploy:dry-run"

_sites: [string]: {
	root:    string
	scripts: [#SiteScript, ...#SiteScript]
	inputs:  [...string]
}

_sites: {
	design: {
		root:    "packages/design-system"
		scripts: [strings.Join([designProject.tasks.check.command, for arg in designProject.tasks.check.args {arg}], " ")]
		inputs: [
			// Each cuenv file glob must match. The parent still exists
			// after the verified mirror workflows are retired.
			"{packages/env.cue,.github/workflows/\(designProject.name)-default.yml,.github/workflows/\(designProject.name)-pullrequest.yml}",
		]
	}
	dev: {
		root:    "projects/rawkode.dev"
		scripts: [_devBuild]
		inputs: [
			// Each cuenv file glob must match. The parent still exists
			// after the verified mirror workflows are retired.
			"{projects/env.cue,.github/workflows/rawkode-dev-default.yml,.github/workflows/rawkode-dev-pullrequest.yml}",
			"tools/academy-service-checks/migrations.ts",
			"projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf",
		]
	}
	klustered: {
		root: "projects/klustered.dev"
		scripts: [
			strings.TrimPrefix(klusteredProject.tasks.check.args[1], _prefix),
			strings.TrimPrefix(klusteredProject.tasks.build.args[1], _prefix),
		]
		inputs: ["{projects/env.cue,.github/workflows/\(klusteredProject.name)-pullrequest.yml}"]
	}
	news: {
		root: "projects/rawkode.news"
		scripts: [
			strings.TrimPrefix(newsProject.tasks.build.args[1], _prefix),
		]
		inputs: ["{projects/env.cue,.github/workflows/\(newsProject.name)-pullrequest.yml}"]
	}
	studio: {
		root: "projects/rawkode.studio"
		scripts: [
			strings.TrimPrefix(studioProject.tasks.check.args[1], _prefix),
			strings.TrimPrefix(studioProject.tasks.test.args[1], _prefix),
			strings.TrimPrefix(studioProject.tasks.build.args[1], _prefix),
			strings.TrimPrefix(studioProject.tasks.deploy."dry-run".args[1], _prefix),
		]
		inputs: [
			"{projects/env.cue,.github/workflows/\(studioProject.name)-pullrequest.yml}",
			"projects/rawkode.academy/platform/notifications/\(check_inputs.#Code)",
			"projects/rawkode.academy/codegen/\(check_inputs.#Code)",
		]
	}
	website: {
		root:    "projects/rawkode.academy/website"
		scripts: [_websiteBuild]
		inputs: [
			"projects/env.cue",
			// Each cuenv file glob must match. The parent still exists
			// after the verified mirror workflow is retired.
			"{projects/rawkode.academy/env.cue,.github/workflows/rawkode-academy-website-pullrequest.yml}",
			"projects/rawkode.academy/website/src/webcontainer-demos/**",
			"content/articles/**", "content/series/**",
			"packages/design-system/\(check_inputs.#Code)", "packages/guest-scope/\(check_inputs.#Code)", "packages/live-viewer/\(check_inputs.#Code)", "packages/rich-text/\(check_inputs.#Code)",
			"projects/rawkode.academy/codegen/\(check_inputs.#Code)",
			"projects/rawkode.academy/platform/email-preferences/\(check_inputs.#Code)",
			"projects/rawkode.academy/platform/notifications/\(check_inputs.#Code)",
			"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/\(check_inputs.#Code)",
			"projects/rawkode.academy/games/secrets-of-kubernetes/constants/\(check_inputs.#Code)",
			"projects/rawkode.academy/games/secrets-of-kubernetes/leaderboard/\(check_inputs.#Code)",
			"projects/rawkode.academy/games/secrets-of-kubernetes/player-learned-phrases/\(check_inputs.#Code)",
			"projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/\(check_inputs.#Code)",
			"projects/rawkode.academy/games/secrets-of-kubernetes/share-cards/\(check_inputs.#Code)",
		]
	}
}

tasks: {
	siteWorkspace: schema.#Task & {
		hermetic: false
		command:  "bash"
		args: ["-euo", "pipefail", "-c", """
			cd "$(git rev-parse --show-toplevel)"
			bash tools/academy-service-checks/sites/workspace.sh "$@"
			""", "workspace", for _, site in _sites {site.root}]
		inputs: [schema.#ModuleFiles & {
			paths: [
				for path in check_inputs.#Install {path},
				"tools/academy-service-checks/env.cue", "tools/academy-service-checks/sites.cue",
				"tools/academy-service-checks/sites/**", "cuenv.lock", "cue.mod/**", "env.cue",
				"flake.nix", "flake.lock", "flakes/**",
			]
		}]
	}
	for name, site in _sites {
		("site-\(name)"): schema.#Task & {
			hermetic:  false
			dependsOn: [_siteTasks.siteWorkspace]
			env:       {ASTRO_TELEMETRY_DISABLED: "1", WRANGLER_SEND_METRICS: "false"}
			command:   "bash"
			args: ["-euo", "pipefail", "-c", """
				cd "$(git rev-parse --show-toplevel)/\(site.root)"
				\(strings.Join(site.scripts, "\n"))
				"""]
			inputs: [schema.#ModuleFiles & {paths: list.Concat([["\(site.root)/\(check_inputs.#Code)"], site.inputs])}]
		}
	}
}
