package cuenv

import "github.com/cuenv/cuenv/schema"

#AcademyProject

name:        "rawkode-academy-platform-zitadel-zulip-connector"
displayName: "Zitadel Zulip Connector"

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
		args: ["x", "wrangler", "deploy"]
	}
}
