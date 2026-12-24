package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/infrastructure/deploys"
)

schema.#Project

// rawkode.chat: the Waddle chat embedded in a static shell, deployed from the
// library build Waddle's CI publishes (ghcr.io/waddle-social/waddle/chat-lib:main) and pointed at the
// hosted Waddle tenant at waddle.rawkode.chat.
name:        "rawkode-chat"
displayName: "Rawkode Chat"
group:       "Sites"

// Deployed by Tartan: the secrets come from Infisical, not 1Password.
_ownEnvironment:     true
_ownCloudflareToken: true
env: environment: production: deploys.#Worker

// The site has a lockfile of its own, which deploy.ts installs from.
_ciSkipBunWorkspace: true

let _t = tasks

ci: pipelines: {
	default: {
		providers: ["tartan"]
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
			// The hosted server runs waddle:main, so the client follows
			// chat-lib:main; the daily run picks up new upstream builds.
			scheduled: "17 5 * * *"
		}
		tasks: [_t.deploy]
	}
}

tasks: {
	// Pulls the published client, builds the site and deploys it with cf, all in
	// one task: cuenv gives each task its own TMPDIR, so nothing is handed
	// between tasks.
	deploy: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["deploy.ts"]
		// Without inputs, every push to main would deploy the site.
		inputs: [
			"astro.config.mjs",
			"brand-assets.mjs",
			"bun.lock",
			"cloudflare.config.ts",
			"deploy.ts",
			"env.cue",
			"package.json",
			"public/**",
			"src/**",
			"tsconfig.json",
		]
	}
}
