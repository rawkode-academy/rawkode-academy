package cuenv

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
	"github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/lifecycle"
	"github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/render"
)

// Keep the existing state identity. Cuenv resolves real provider IDs under
// the apply lock. Both operator checkpoints publish only public evidence.
for _, site in cloud.deployment {
	_orders: close({})
	let p = cloud.production

	// The pinned scw client requires both defaults even on a fresh host
	// where the request explicitly specifies the project and zone.
	let scope = [{allowInfrastructure: ["plan", "apply", "import"]}]
	env: {
		SCW_DEFAULT_ORGANIZATION_ID: {value: site.organizationID, policies: scope}
		SCW_DEFAULT_PROJECT_ID:      {value: p.project, policies: scope}
	}
	let hosts = render.#ApprovedSources
	let services = lifecycle.#Services & {
		ca:         site.clusterCA
		digest:     site.platformDigest
		generation: site.credentialGeneration
		initialize: site.bootstrap
		gateway:    p.versions.gatewayAPI
		machines:   [p.nodes, [p.api, p.schematic, p.uplink, p.disk, p.versions.talos, p.versions.kubernetes, hosts]]
		networking: [p.versions.cilium, p.versions.gatewayAPI, render.cilium]
		platform:   [p.versions.flux, render.bootstrap, render.store]
	}
	let root = infrastructure.resources
	let cluster = {cluster_ca: site.clusterCA}
	let edge = cluster & {gateway_ip: hosts.gateway, host_key: site.gatewaySSHKey}
	let evidence = cluster & {for k, _ in p.nodes {"\(k)_id": root[k].outputs.id}}
	infrastructure: {
		providers: cloud: {source: "rawkode/cloud", path: "../../projects/rawkode.cloud/.tmp/terraform-provider-cloud"}
		resources: {
			// Registry resources also wait for successful live fleet checks.
			for name in ["vpc", "private", "address_cp01", "address_cp02", "address_cp03", "observer", "eso", "eso_login"] {
				(name): dependsOn: ["preflight"]
			}
			preflight: {
				type:          "cloud_preflight"
				configuration: edge & {revision: services.machineRevision, billing: site.buy}
			}
			for k, node in p.nodes {
				(k): {
					type:      "cloud_order"
					dependsOn: ["preflight", "address_\(k)", "private"]
					outputs: id: type: "string"
					configuration: {
						slot:          k
						name:          node.name
						private_ip:    node.ip
						project_id:    p.project
						zone:          p.zone
						offer_id:      site.offerID
						option_id:     site.optionID
						option_mode:   site.optionMode
						commitment:    site.commitment
						monthly_cents: "\(site.maxMonthlyCents)"
						setup_cents:   "\(site.maxSetupCents)"
						network_id:    root.private.outputs.id
						ipam_id:       root["address_\(k)"].outputs.id
					}
				}
			}
			disks: {
				type:          "cloud_disks"
				configuration: evidence
				outputs: {for k, _ in p.nodes for field in ["disk_serial", "vlan", "schematic", "image_sha256", "write_approval"] {
					"\(k)_\(field)": type: "string"
				}}
			}
			peers: {
				type:          "cloud_peers"
				configuration: evidence
				dependsOn:     [for k, _ in p.nodes {"install_\(k)"}]
				outputs:       {for k, _ in p.nodes {"\(k)_fingerprint": type: "string"}}
			}
			for k, node in p.nodes {
				let identity = cluster & {
					slot:       k
					server_id:  root[k].outputs.id
					private_ip: node.ip
					isolation:  site.isolation
					revision:   services.machineRevision
					for field in ["disk_serial", "vlan", "schematic", "image_sha256", "write_approval"] {
						(field): root.disks.outputs["\(k)_\(field)"]
					}
				}
				"install_\(k)": {
					type:          "cloud_install"
					configuration: identity
				}
				"machine_\(k)": {
					type:          "cloud_machine"
					dependsOn:     ["install_\(k)"]
					configuration: identity & {fingerprint: root.peers.outputs["\(k)_fingerprint"]}
				}
			}
			for name in ["quorum", "gateway", "cilium"] {(name): services.resources[name]}
			platform: {type: services.resources.platform.type, configuration: services.resources.platform.configuration, dependsOn: ["cilium", "eso_login"]}

			warpgate: {
				type:      "cloud_warpgate"
				dependsOn: ["platform"]
				configuration: edge & {
					source_digest: site.platformDigest
					revision:      hex.Encode(sha256.Sum256(json.Marshal([p.warpgate, render.warpgate, render.resources, site.credentialGeneration, site.platformDigest])))
				}
			}
		}
	}
}
