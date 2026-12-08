package cuenv

import gen "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/codegen"

// Show seasons: a show's seasons and their scheduled episodes (date, time and
// the watch, replay and lab links as they become known). Other services attach
// to a season by id, e.g. supporters credited on a season. Rows are seeded by
// migration until there is a write-model.
_service: gen.#PlatformService & {
	serviceName:       "show-seasons"
	servicePrefix:     "platform"
	includeWriteModel: false
	bindings: {
		d1Databases: [{
			binding:      "DB"
			databaseName: "platform-show-seasons"
			// Provisioned by infrastructure/platform-databases; copy the id Cloudflare
			// assigns on its first apply here (the zero id is a placeholder).
			databaseId: "00000000-0000-0000-0000-000000000000"
		}]
	}
}

codegen: _service.codegen
