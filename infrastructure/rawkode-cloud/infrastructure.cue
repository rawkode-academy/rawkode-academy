package cuenv

import (
	"encoding/json"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"
)

let fleet = cloud.production
let regional = {project_id: fleet.project, region: fleet.region}
let inventory = fleet.nodes

_orders: close({for slot, _ in inventory {(slot)?: cloud.#Order}})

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
	providers: {
		scaleway: {
			source:        "scaleway/scaleway"
			version:       "2.95.0"
			configuration: {project_id: fleet.project, region: fleet.region, zone: fleet.zone}
		}
		infisical: {
			source:        "infisical/infisical"
			version:       "0.20.10"
			configuration: {host: "https://app.infisical.com", auth: universal: {}}
		}
	}

	resources: {
		vpc: {
			type:          "scaleway_vpc"
			configuration: regional & {name: fleet.name}
			outputs: id: type: "string"
		}
		private: {
			type: "scaleway_vpc_private_network"
			configuration: regional & {
				name:        fleet.network
				vpc_id:      infrastructure.resources.vpc.outputs.id
				ipv4_subnet: [{subnet: fleet.subnet}]
			}
			outputs: id: type: "string"
		}
		for slot, node in inventory {
			"address_\(slot)": {
				type: "scaleway_ipam_ip"
				configuration: regional & {
					address: node.ip
					source:  [{private_network_id: infrastructure.resources.private.outputs.id}]
					tags:    [node.name]
				}
			}
		}

		// Scaleway models options and private_network as sets. Pin reviewed
		// IDs instead of placing cuenv output references inside set elements.
		for slot, order in _orders {
			(slot): {
				type:      "scaleway_baremetal_server"
				dependsOn: ["address_\(slot)", "private"]
				configuration: {
					name:                     inventory[slot].name
					project_id:               fleet.project
					zone:                     fleet.zone
					offer:                    order.offerID
					protected:                true
					install_config_afterward: true
					options:                  order.options
					private_network:          [{id: order.networkID, ipam_ip_ids: [order.ipamID]}]
					tags:                     ["rawkode-cloud", slot]
				}
			}
		}

		// Only Tartan's workload folder. Never grant the store access to
		// /projects/rawkode-cloud, infrastructure state or Talos credentials.
		observer: {
			type: "infisical_project_role"
			configuration: {
				project_id: _infisicalSecret.projectId
				name:       "Rawkode Cloud workload reader"
				slug:       "rawkode-cloud-workloads"
				permissions_v2: [{
					subject: "secrets"
					action:  ["describeSecret", "readValue"]
					conditions: json.Marshal({
						environment: "$eq": _infisicalSecret.environment
						secretPath: "$eq":  "/projects/tartan"
					})
				}]
			}
			outputs: slug: type: "string"
		}
		eso: {
			type: "infisical_project_scoped_identity"
			configuration: {
				project_id:            _infisicalSecret.projectId
				name:                  "rawkode-cloud-external-secrets"
				has_delete_protection: true
				roles:                 [{role_slug: infrastructure.resources.observer.outputs.slug}]
			}
			outputs: id: type: "string"
		}
		eso_login: {
			type: "infisical_identity_universal_auth"
			configuration: {
				identity_id:          infrastructure.resources.eso.outputs.id
				access_token_ttl:     3600
				access_token_max_ttl: 3600
			}
		}
	}
}
