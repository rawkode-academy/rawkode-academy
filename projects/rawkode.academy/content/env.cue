package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-content"
displayName: "Content"

env: {
	SERVICE_NAME: "content"
}

tasks:   _service.tasks
codegen: _service.codegen
