package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project
name: "rawkode-tools-error-collector"
displayName: "Private error collector"

tasks: test: schema.#Task & {
	hermetic: false
	command: "bun"
	args: ["run", "test"]
	inputs: ["src/**", "pilots/**", "test/**", "package.json", "wrangler.jsonc"]
}
