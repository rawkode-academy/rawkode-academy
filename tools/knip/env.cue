package cuenv

import "github.com/cuenv/cuenv/schema"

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
		tasks: [_t.check]
	}
}

tasks: {
	check: schema.#Task & {
		hermetic: false
		dir: from: "module"
		command: "bun"
		args: ["run", "knip", "--max-issues", "884"]

		inputs: [
			schema.#ModuleFiles & {paths: ["bun.lock", "knip.json", "package.json", "packages/**", "projects/**"]},
			"env.cue",
		]
	}
}
