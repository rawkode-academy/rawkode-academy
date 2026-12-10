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
			// Provisioned by infrastructure/platform-databases. No id here: wrangler
			// looks the database up by name when it migrates and deploys.
		}]
	}
}

codegen: _service.codegen
