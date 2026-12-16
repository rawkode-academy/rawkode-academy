package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-link"
displayName: "Rawkode Link"
group:       "Sites"

let _t = tasks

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
}

tasks: {
	deploy: schema.#Task & {
		hermetic: false
		command:  "bun"
		args: ["x", "cf", "deploy", "--no-provision"]
	}
}
