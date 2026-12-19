package lifecycle

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"net"
)

#Hash: string & =~"^[0-9a-f]{64}$"
#Hardware: {
	serverID:      string & =~"^[a-f0-9]{8}(-[a-f0-9]{4}){3}-[a-f0-9]{12}$"
	serial:        string & =~"^[A-Za-z0-9._-]+$"
	vlan:          int & >=1 & <=4094
	imageSHA256:   #Hash
	schematic:     #Hash
	approveWrite!: "install-\(serverID)-\(serial)"
}
#Pin: string & =~"^[A-Za-z0-9+/]{43}=$"
#Admission: {
	enrollment:           close({verified?: {cp01: #Pin, cp02: #Pin & !=cp01, cp03: #Pin & !=cp01 & !=cp02}})
	clusterCA:            #Hash
	isolation!:           "external-acl-confirmed"
	bootstrap!:           "initialize-empty-quorum"
	platformDigest:       #Hash
	credentialGeneration: int & >=1
	cp01:                 #Hardware
	cp02:                 #Hardware & {serverID: !=cp01.serverID, serial: !=cp01.serial}
	cp03:                 #Hardware & {serverID: !=cp01.serverID & !=cp02.serverID, serial: !=cp01.serial & !=cp02.serial}
}

// Only public intent belongs here. Each address and dependency is native
// Cuenv infrastructure. There is no script, state file or token in the plan.
#Rollout: {
	admission:      #Admission
	nodes:          {for k in ["cp01", "cp02", "cp03"] {(k): {ip: net.IPv4 & =~"^10[.]", name: string, ...}}}
	machineIntent:  _
	ciliumIntent:   _
	platformIntent: _
	gatewayVersion: "v1.4.1"
	let gate = admission
	let members = nodes
	let cluster = {cluster_ca: gate.clusterCA}
	let services = #Services & {
		ca:         gate.clusterCA
		digest:     gate.platformDigest
		generation: gate.credentialGeneration
		initialize: gate.bootstrap
		gateway:    gatewayVersion
		machines:   [members, machineIntent]
		networking: ciliumIntent
		platform:   platformIntent
	}
	let machineRevision = services.machineRevision
	providers: cloud: {
		source: "rawkode/cloud"
		path:   ".tmp/terraform-provider-cloud"
	}
	resources: {
		for k, node in members {
			let row = gate[k]
			let identity = cluster & {
				slot:           k
				server_id:      row.serverID
				private_ip:     node.ip
				vlan:           "\(row.vlan)"
				schematic:      row.schematic
				isolation:      gate.isolation
				revision:       machineRevision
				write_approval: row.approveWrite
				disk_serial:    row.serial
				image_sha256:   row.imageSHA256
			}
			"install_\(k)": {
				type:          "cloud_install"
				configuration: identity
			}
			for _, pins in gate.enrollment {
				"machine_\(k)": {
					type:          "cloud_machine"
					dependsOn:     ["install_\(k)"]
					configuration: identity & {fingerprint: pins[k]}
				}
			}
		}
		for _, _ in gate.enrollment {
			for key, svc in services.resources {(key): svc}
		}
	}
}

// Both the isolated tests and the Scaleway graph use the same quorum and
// platform definitions. No script orders the cluster lifecycle.
#Services: {
	ca:         #Hash
	digest:     #Hash
	generation: int & >=1
	initialize: string
	gateway:    string
	machines:   _
	networking: _
	platform:   _
	let version = gateway
	let cluster = {cluster_ca: ca}
	let gatewayChecksums = {"v1.4.1": "553327e0ff32a1a2be446bf93823c8413cf9253ac6a6d5407eebd1e8d269f69e"}
	machineRevision: hex.Encode(sha256.Sum256(json.Marshal(machines)))
	let networkRevision = hex.Encode(sha256.Sum256(json.Marshal(networking)))
	let platformRevision = hex.Encode(sha256.Sum256(json.Marshal([platform, generation, digest])))
	resources: {
		quorum: {
			type:          "cloud_etcd"
			dependsOn:     ["machine_cp01", "machine_cp02", "machine_cp03"]
			configuration: cluster & {approval: initialize, revision: machineRevision}
		}
		gateway: {
			type:          "cloud_gateway"
			dependsOn:     ["quorum"]
			configuration: cluster & {revision: gatewayChecksums[version]}
		}
		cilium: {
			type:          "cloud_cilium"
			dependsOn:     ["gateway"]
			configuration: cluster & {revision: networkRevision}
		}
		platform: {
			type:          "cloud_platform"
			dependsOn:     ["cilium"]
			configuration: cluster & {revision: platformRevision, source_digest: digest}
		}
	}
}
