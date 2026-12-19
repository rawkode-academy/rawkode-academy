package cuenv

import (
	"github.com/cuenv/cuenv/schema"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
)

schema.#Project

name:        "rawkode-cloud"
displayName: "Rawkode Cloud"
group:       "Infrastructure"

_ownEnvironment:     true
_ownCloudflareToken: true

let slots = cloud.production.nodes
let secret = _infisicalSecret & {secretPath: "/projects/rawkode-cloud"}
let inventory = [for k, _ in slots for verb in ["inspect", "image", "upgrade"] {"\(verb)-\(k)"}]
let recovery = ["health", "snapshot", "restore", "admin", "upgrade-k8s"]

env: {
	// The split controller is retired. Keep state inspection for recovery.
	RAWKODE_LEGACY_READ_ONLY: {
		value:    schema.#ExecSecret & {command: "false", args: []}
		policies: [{allowInfrastructure: ["apply", "destroy", "import"]}]
	}
	SCW_ACCESS_KEY: {value: secret & {secretName: "SCW_ACCESS_KEY"}, policies: [{allowTasks: inventory, allowInfrastructure: ["plan", "apply", "import"]}]}
	SCW_SECRET_KEY: {value: secret & {secretName: "SCW_SECRET_KEY"}, policies: [{allowTasks: inventory, allowInfrastructure: ["plan", "apply", "import"]}]}
	TALOS_SECRETS_YAML: {
		value:    secret & {secretName: "TALOS_SECRETS_YAML"}
		policies: [{allowTasks: recovery, allowInfrastructure: ["plan", "apply", "import"]}, {allowTasks: [for k, _ in slots {"upgrade-\(k)"}]}]
	}
	for key in ["ESO_CLIENT_ID", "ESO_CLIENT_SECRET"] {
		(key): {value: secret & {secretName: key}, policies: [{allowInfrastructure: ["apply"]}]}
	}
}

tasks: {
	login:    {command: "bash", args: ["ops/login.sh"]}
	warpgate: {command: "bash", args: ["ops/warpgate.sh"]}
	// Read the shared CUE module and use the operator’s local tools and files.
	[string]: hermetic: false
	"build-provider": {command: "env", args: ["CGO_ENABLED=0", "go", "-C", "provider", "build", "-mod=readonly", "-trimpath", "-o", "../.tmp/terraform-provider-cloud", "."]}
	preview:          {command: "cue", args: ["export", "./model", "-e", "production", "--out", "yaml"]}
	check:            {command: "bash", args: ["tests/check.sh"]}
	for k, _ in slots {
		for action in ["inspect", "image", "upgrade"] {
			"\(action)-\(k)": {command: "bash", args: ["ops/\(action).sh", k]}
		}
	}
	for action in recovery {
		(action): {command: "bash", args: ["ops/\(action).sh"]}
	}
}
