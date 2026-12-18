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
let inventory = [for k, _ in slots for verb in ["inspect", "image", "install", "join", "upgrade"] {"\(verb)-\(k)"}]
let recovery = ["bootstrap", "platform", "health", "snapshot", "restore", "admin", "upgrade-k8s"]

env: {
	SCW_ACCESS_KEY: {value: secret & {secretName: "SCW_ACCESS_KEY"}, policies: [{allowTasks: inventory}]}
	SCW_SECRET_KEY: {value: secret & {secretName: "SCW_SECRET_KEY"}, policies: [{allowTasks: inventory}]}
	TALOS_SECRETS_YAML: {
		value:    secret & {secretName: "TALOS_SECRETS_YAML"}
		policies: [{allowTasks: recovery}, {allowTasks: [for k, _ in slots for verb in ["join", "upgrade"] {"\(verb)-\(k)"}]}]
	}
	NETBIRD_SETUP_KEY: {
		value:    secret & {secretName: "NETBIRD_SETUP_KEY"}
		policies: [{allowTasks: [for k, _ in slots {"join-\(k)"}]}]
	}
	for key in ["ESO_CLIENT_ID", "ESO_CLIENT_SECRET"] {
		(key): {value: secret & {secretName: key}, policies: [{allowTasks: ["platform"]}]}
	}
}

tasks: {
	// Read the shared CUE module and use the operator’s local tools and files.
	[string]: hermetic: false
	preview: {command: "cue", args: ["export", "./model", "-e", "production", "--out", "yaml"]}
	check:   {command: "bash", args: ["tests/check.sh"]}
	for k, _ in slots {
		for action in ["inspect", "image", "install", "join", "upgrade", "login"] {
			"\(action)-\(k)": {command: "bash", args: ["ops/\(action).sh", k]}
		}
	}
	for action in recovery {
		(action): {command: "bash", args: ["ops/\(action).sh"]}
	}
}
