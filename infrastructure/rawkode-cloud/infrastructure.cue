package cuenv

import (
	"encoding/json"
	cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"

	scaleway_provider "registry.terraform.io/scaleway/scaleway:scaleway_provider"
	"registry.terraform.io/scaleway/scaleway/resources/scaleway_vpc"
	"registry.terraform.io/scaleway/scaleway/resources/scaleway_vpc_private_network"
	"registry.terraform.io/scaleway/scaleway/resources/scaleway_ipam_ip"
	"registry.terraform.io/scaleway/scaleway/resources/scaleway_baremetal_server"
	infisical_provider "registry.terraform.io/infisical/infisical:infisical_provider"
	"registry.terraform.io/infisical/infisical/resources/infisical_project_role"
	"registry.terraform.io/infisical/infisical/resources/infisical_project_scoped_identity"
	"registry.terraform.io/infisical/infisical/resources/infisical_identity_universal_auth"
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
		scaleway: scaleway_provider.#Provider & {
			configuration: {project_id: fleet.project, region: fleet.region, zone: fleet.zone}
		}
		infisical: infisical_provider.#Provider & {
			configuration: {host: "https://app.infisical.com", auth: universal: {}}
		}
	}

	resources: {
		vpc: scaleway_vpc.#Resource & {
			configuration: regional & {name: fleet.name}
		}
		private: scaleway_vpc_private_network.#Resource & {
			configuration: regional & {
				name:        fleet.network
				vpc_id:      infrastructure.resources.vpc.outputs.id
				ipv4_subnet: [{subnet: fleet.subnet}]
			}
		}
		for slot, node in inventory {
			"address_\(slot)": scaleway_ipam_ip.#Resource & {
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
			(slot): scaleway_baremetal_server.#Resource & {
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
		observer: infisical_project_role.#Resource & {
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
		}
		eso: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id:            _infisicalSecret.projectId
				name:                  "rawkode-cloud-external-secrets"
				has_delete_protection: true
				roles:                 [{role_slug: infrastructure.resources.observer.outputs.slug}]
			}
		}
		eso_login: infisical_identity_universal_auth.#Resource & {
			configuration: {
				identity_id:          infrastructure.resources.eso.outputs.id
				access_token_ttl:     3600
				access_token_max_ttl: 3600
			}
		}
	}
}
