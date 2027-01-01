package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-link"
displayName: "Rawkode Link"
group:       "Sites"

tasks: {
	deploy: schema.#Task & {
		hermetic: false
		command:  "bun"
		args:     ["x", "cf", "deploy", "--no-provision"]
	}
}
