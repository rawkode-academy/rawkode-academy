package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-design-system"
displayName: "Design System"

tasks: {
	check: schema.#Task & {
		hermetic: false
		command:  "bun"
		args:     ["run", "check"]

		inputs: [
			schema.#ModuleFiles & {paths: ["bun.lock"]},
			schema.#ModuleFiles & {paths: ["package.json"]},
			"env.cue",
			"package.json",
			"panda.config.ts",
			"src/**",
			"tsconfig.json",
		]
	}
}
