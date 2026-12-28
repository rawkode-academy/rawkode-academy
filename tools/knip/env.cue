package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	"github.com/rawkode-academy/rawkode-academy/tools/check-inputs:check_inputs"
)

schema.#Project

// Repository-wide knip (unused files, exports and dependencies). It runs at
// the module root against every Bun workspace, configured by /knip.json.
//
// The repository still has 884 findings, so the check is a ratchet: it fails
// when the total goes above --max-issues. Lower the number as findings are
// fixed; never raise it.
name: "knip"

let _t = tasks

// Runs on Tartan CI, where pull requests live; GitHub is only a mirror. Main
// does not require it yet (`checks` in /tartan.cue).
ci: pipelines: {
	check: {
		providers: ["tartan"]
		when: {
			branch: ["main"]
			pullRequest: true
			manual:      true
			// Every task in full, every night: a push runs only what its files changed.
			scheduled: "12 1 * * *"
		}
		tasks: [_t.check]
	}
}

tasks: {
	// Tartan CI runs `cuenv ci` without the workspace's Bun install, and the
	// generated package.json files are not committed, so the task materialises
	// them and installs the workspace itself before knip runs. Install scripts
	// stay off: knip only reads the packages.
	//
	// Only `cuenv sync codegen -A` runs, not `cuenv sync -A`: the full sync ends
	// by installing infrastructure provider types from registry.terraform.io,
	// which Tartan's build machines cannot reach, and knip does not read them.
	// Codegen stays strict, so any failure to generate fails the task.
	check: schema.#Task & {
		hermetic: false
		dir: from: "module"
		command: "bash"
		args: ["-euo", "pipefail", "-c", """
			cuenv sync codegen -A
			bun install --frozen-lockfile --ignore-scripts
			bun run knip --max-issues 884
			"""]

		// Everything knip reads: the workspace's packages and projects, the
		// root and infrastructure sources it also scans, its own config, and the root
		// .gitignore, since it skips what that names.
		inputs: [
			schema.#ModuleFiles & {paths: [
				".gitignore", "knip.json", "env.cue",
				for path in check_inputs.#EveryProject {path},
				for path in check_inputs.#Install {path},
				for directory in ["tools", "packages", "projects", "infrastructure", "content", "presentations"] {"\(directory)/\(check_inputs.#Code)"},
			]},
			"env.cue",
		]
	}
}
