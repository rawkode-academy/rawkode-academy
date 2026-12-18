package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:                "infrastructure-rawkode-cloud"
displayName:         "Rawkode Cloud infrastructure"
_ownEnvironment:     true
_ownCloudflareToken: true

// Only operator-invoked plans and applies. No CI identity or auto-apply.
let access = [{allowInfrastructure: ["plan", "apply", "import"]}]
let scw = _infisicalSecret & {secretPath: "/projects/rawkode-cloud"}
env: {
	for key in ["SCW_ACCESS_KEY", "SCW_SECRET_KEY"] {
		(key): {value: scw & {secretName: key}, policies: [{allowInfrastructure: ["plan", "apply", "import"], allowTasks: ["quote-cp01", "quote-cp02", "quote-cp03"]}]}
	}
	INFISICAL_AUTH_METHOD: {value: "universal", policies: access}
	for key in ["CLIENT_ID", "CLIENT_SECRET"] {
		"INFISICAL_UNIVERSAL_AUTH_\(key)": {
			value:    schema.#ExecSecret & {command: "printenv", args: ["INFISICAL_\(key)"]}
			policies: access
		}
	}
}

tasks: {
	// Read the shared CUE module and use the operator’s local tools and files.
	[string]: hermetic: false
	preview: {command: "cue", args: ["export", ".", "-e", "{for k, v in infrastructure.resources {(k): {type: v.type, configuration: v.configuration}}}", "--out", "yaml"]}
	for k in ["cp01", "cp02", "cp03"] {
		"quote-\(k)": {command: "bash", args: ["quote.sh", k]}
	}
}
