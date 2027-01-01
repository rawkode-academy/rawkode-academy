package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "rawkode-academy-platform-email-preferences"
displayName: "Email Preferences"

env: {
	SERVICE_NAME: "email-preferences"
}

tasks:   _service.tasks
codegen: _service.codegen
