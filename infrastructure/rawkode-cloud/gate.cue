package cuenv

import "github.com/cuenv/cuenv/schema"

// Cuenv resolves allowed command inputs before launching any provider apply,
// including deletes of resources that are no longer in the desired graph.
// This command only returns a constant. State contents never enter env.
env: {
	RAWKODE_FLEET_GUARD: {
		value: schema.#ExecSecret & {
			command: "python3"
			args:    ["-I", "../../projects/rawkode.cloud/ops/guard.py"]
		}
		policies: [{allowInfrastructure: ["apply"]}]
	}
	RAWKODE_NO_DESTROY: {
		value:    schema.#ExecSecret & {command: "false", args: []}
		policies: [{allowInfrastructure: ["destroy"]}]
	}
}
