package cuenv

import gen "github.com/rawkode-academy/rawkode-academy/projects/rawkode.academy/codegen"

// Show seasons: a show's seasons and their scheduled episodes (date, time and
// the watch, replay and lab links as they become known). Other services attach
// to a season by id, e.g. supporters credited on a season. Migrations carry
// schema only; rows are imported after deploy.
_service: gen.#PlatformService & {
	serviceName:       "show-seasons"
	servicePrefix:     "platform"
	includeWriteModel: false
	bindings: {
		d1Databases: [{
			binding:      "DB"
			databaseName: "platform-show-seasons"
			databaseId:   "bc6ea90b-bda4-495a-83ab-c92be2310e43"
			// Provisioned by infrastructure/platform-databases. The id is pinned
			// because deploys run with --no-provision and never create resources.
		}]
	}
}

codegen: _service.codegen
