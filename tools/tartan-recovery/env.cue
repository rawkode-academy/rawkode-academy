package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

// The manual drill uses temporary Git and OCI fixtures. No registry login,
// cluster access, publication or production environment is involved.
name:                "tartan-recovery"
displayName:         "Tartan recovery"
_ownEnvironment:     true
_ownCloudflareToken: true
_ciSkipBunWorkspace: true

let _t = tasks
ci: pipelines: rehearsal: {
	providers: ["tartan"]
	when: manual: true
	tasks: [_t.drill]
}

tasks: drill: schema.#Task & {
	hermetic: false
	command:  "bash"
	args: ["-euo", "pipefail", "-c", """
		bash ./offline-cuenv.test.sh
		exec bun test ./kit.test.ts ./modules.test.ts ./tt.test.ts
		"""]
}
