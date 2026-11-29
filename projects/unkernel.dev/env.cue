package cuenv

import (
	"list"

	"github.com/cuenv/cuenv/schema"
)

schema.#Project

name: "unkernel-dev"

// A static site: the Linux VM (v86, WebAssembly) runs in the visitor's
// browser, so the Worker only serves assets and holds no secrets. Tasks run in
// this directory's flake.nix dev shell (Node), pinned by flake.lock.

let _t = tasks

let _npm = "npm ci --workspaces=false --no-audit --no-fund >/dev/null && "
let _sources = ["src/**", "index.html", "scripts/**", "package.json", "package-lock.json", "vite.config.ts", "wrangler.jsonc", "tsconfig.json", "flake.nix", "flake.lock"]

ci: pipelines: {
	default: {
		environment: "production"
		when: {
			branch: ["main"]
			defaultBranch: true
			manual:        true
		}
		tasks: [_t.deploy]
	}

	// Pull requests run the type check and a full build (which fetches and
	// verifies the VM assets); they hold no credentials.
	pullRequest: {
		when: pullRequest: true
		tasks: [_t.check, _t.build]
	}
}

tasks: [string]: hermetic: false

tasks: {
	dev: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run dev --workspaces=false"]
		inputs: _sources
	}

	check: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run check --workspaces=false"]
		inputs: _sources
	}

	build: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run build --workspaces=false"]
		inputs: _sources
		outputs: ["dist/**"]
	}

	deploy: schema.#Task & {
		command: "sh"
		args: ["-c", _npm + "npm run build --workspaces=false && npx --no-install wrangler deploy"]
		inputs: list.Concat([_sources, ["env.cue"]])
	}
}
