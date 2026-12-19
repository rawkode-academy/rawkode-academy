package cuenv

import (
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
	"github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/lifecycle"
	"github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/render"
)

_commission: close({production?: lifecycle.#Admission})
// Never authorize the older split lifecycle alongside the production graph.
for _, _ in cloud.deployment {
	_commission: close({})
	// Expose the original tenant for read-only reconciliation. Never move
	// the legacy state into the new project or silently treat it as empty.
	infrastructure: {
		state: s3: {
			bucket:          "cuenv-state"
			region:          "auto"
			endpoint:        "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
			accessKeyId:     _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
		}
		providers: {}
		resources: {}
	}
}
let fleet = cloud.production
for _, gate in _commission {
	let graph = lifecycle.#Rollout & {
		admission:      gate
		gatewayVersion: fleet.versions.gatewayAPI
		nodes:          fleet.nodes
		machineIntent:  [fleet.api, fleet.schematic, fleet.uplink, fleet.disk, fleet.versions.talos, fleet.versions.kubernetes, render.#ApprovedSources]
		ciliumIntent:   [fleet.versions.cilium, fleet.versions.gatewayAPI, render.cilium]
		platformIntent: [fleet.versions.flux, render.bootstrap, render.store]
	}
	infrastructure: {
		state: s3: {
			bucket:          "cuenv-state"
			region:          "auto"
			endpoint:        "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
			accessKeyId:     _readOnly & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
			secretAccessKey: _readOnly & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
			context: apply: {
				accessKeyId:     _readWrite & {secretName: "CUENV_STATE_ACCESS_KEY_ID"}
				secretAccessKey: _readWrite & {secretName: "CUENV_STATE_SECRET_ACCESS_KEY"}
			}
		}
		providerEnvironment: "isolated"
		providers:           graph.providers
		resources:           graph.resources
	}
}
