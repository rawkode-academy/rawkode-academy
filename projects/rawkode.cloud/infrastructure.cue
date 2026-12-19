@extern(embed)

package cuenv

import (
	"encoding/yaml"
	"list"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_dns_record"
	"registry.terraform.io/hetznercloud/hcloud:hcloud_provider"
	"registry.terraform.io/hetznercloud/hcloud/data/hcloud_image"
	hcloud_load_balancer_data "registry.terraform.io/hetznercloud/hcloud/data/hcloud_load_balancer"
	hcloud_network_data "registry.terraform.io/hetznercloud/hcloud/data/hcloud_network"
	hcloud_placement_group_data "registry.terraform.io/hetznercloud/hcloud/data/hcloud_placement_group"
	hcloud_server_data "registry.terraform.io/hetznercloud/hcloud/data/hcloud_server"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_firewall"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_load_balancer"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_load_balancer_network"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_load_balancer_service"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_load_balancer_target"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_network"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_network_subnet"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_placement_group"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_server"
	"registry.terraform.io/hetznercloud/hcloud/resources/hcloud_server_network"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	"registry.terraform.io/infisical/infisical/resources/infisical_secret"
	"registry.terraform.io/netbirdio/netbird:netbird_provider"
	"registry.terraform.io/netbirdio/netbird/resources/netbird_group"
	nb_network "registry.terraform.io/netbirdio/netbird/resources/netbird_network"
	nb_network_resource "registry.terraform.io/netbirdio/netbird/resources/netbird_network_resource"
	nb_network_router "registry.terraform.io/netbirdio/netbird/resources/netbird_network_router"
	nb_policy "registry.terraform.io/netbirdio/netbird/resources/netbird_policy"
	"registry.terraform.io/netbirdio/netbird/resources/netbird_setup_key"
	"registry.terraform.io/siderolabs/talos:talos_provider"
	"registry.terraform.io/siderolabs/talos/data/talos_client_configuration"
	"registry.terraform.io/siderolabs/talos/data/talos_machine_configuration"
	"registry.terraform.io/siderolabs/talos/resources/talos_cluster"
	"registry.terraform.io/siderolabs/talos/resources/talos_cluster_kubeconfig"
	"registry.terraform.io/siderolabs/talos/resources/talos_machine"
	"registry.terraform.io/siderolabs/talos/resources/talos_machine_secrets"
)

_clusterName: "production"
_location:    "fsn1"
_networkZone: "eu-central"

// Bump these to upgrade. One node is upgraded at a time.
_talosVersion:      "v1.13.14"
_kubernetesVersion: "1.36.8"

// Fixed when the cluster was created. Changing the boot image replaces the
// servers, and changing the contract regenerates their configuration.
_bootTalosVersion: "v1.13.14"
_talosSchematic:   "ce4c980550dd2ab1b17bbf2b08801c7eb59418eafe8f279833297925d67c7515"

_networkCIDR:   "10.77.0.0/16"
_subnetCIDR:    "10.77.0.0/24"
_podCIDR:       "10.244.0.0/16"
_netbirdIP:     "10.77.0.10"                       // Routes NetBird peers to this network
_apiEndpointIP: "10.77.0.11"                       // Load balancer, used by the nodes themselves
_apiHost:       "kubernetes.rawkode.cloud"
_zoneID:        "74966f6182319530ff6e643516300350" // rawkode.cloud

// The Talos API is reached over NetBird. Emergency way in without it: list your
// public address in operator.cue, which Git ignores, to use the nodes' public
// addresses instead.
_operatorCIDRs: *[] | [...string]

_controlPlaneServerType: "cx53" // 16 vCPU, 32 GB RAM, 320 GB NVMe
_netbirdServerType:      "cx23"

_controlPlanes: {
	"01": {name: "production-control-plane-01", ip: "10.77.0.12"}
	// `after` makes configuration changes and upgrades roll one node at a time.
	"02": {name: "production-control-plane-02", ip: "10.77.0.13", after: "01"}
	"03": {name: "production-control-plane-03", ip: "10.77.0.14", after: "02"}
}

// Ends where the setup key goes. NetBird's own packages update themselves.
_netbirdSetup: """
	#!/bin/bash
	set -euo pipefail
	export DEBIAN_FRONTEND=noninteractive
	curl -fsSL --retry 5 --retry-connrefused https://pkgs.netbird.io/debian/public.key \\
	  | gpg --dearmor --output /usr/share/keyrings/netbird-archive-keyring.gpg
	echo 'deb [signed-by=/usr/share/keyrings/netbird-archive-keyring.gpg] https://pkgs.netbird.io/debian stable main' \\
	  > /etc/apt/sources.list.d/netbird.list
	echo 'Unattended-Upgrade::Origins-Pattern { "site=pkgs.netbird.io"; };' \\
	  > /etc/apt/apt.conf.d/52netbird
	apt-get -o DPkg::Lock::Timeout=300 update
	apt-get -o DPkg::Lock::Timeout=300 install -y netbird
	netbird up --hostname rawkode-cloud-\(_clusterName) --setup-key '
	"""

_memberIngress: [for _, n in _controlPlanes {subnet: "\(n.ip)/32"}]

_operatorRules: [
	if len(_operatorCIDRs) > 0 {
		description: "Emergency operator access to the Talos API"
		direction:   "in"
		protocol:    "tcp"
		port:        "50000"
		source_ips:  _operatorCIDRs
	},
]

// Hetzner drops ingress that no rule allows. These rules only allow egress.
_egressOnlyRules: [
	{
		description:     "Allow outbound TCP"
		direction:       "out"
		protocol:        "tcp"
		port:            "1-65535"
		destination_ips: ["0.0.0.0/0", "::/0"]
	},
	{
		description:     "Allow outbound UDP"
		direction:       "out"
		protocol:        "udp"
		port:            "1-65535"
		destination_ips: ["0.0.0.0/0", "::/0"]
	},
	{
		description:     "Allow outbound ICMP"
		direction:       "out"
		protocol:        "icmp"
		destination_ips: ["0.0.0.0/0", "::/0"]
	},
]

// Host firewall on each node. The Hetzner firewall does not see private network
// traffic, so this one does. It leaves public sources to the Hetzner firewall:
// a wrong operator address here could only be fixed through the API it blocks.
_networkRules: [
	{
		name:     "kubernetes"
		protocol: "tcp"
		ports:    [6443]
		ingress:  [{subnet: "0.0.0.0/0"}]
	},
	{
		name:     "talos"
		protocol: "tcp"
		ports:    [50000]
		ingress:  [{subnet: "0.0.0.0/0"}]
	},
	{
		name:     "members"
		protocol: "tcp"
		ports:    [50001, 10250]
		ingress:  _memberIngress
	},
	{
		name:     "etcd"
		protocol: "tcp"
		ports:    [2379, 2380]
		ingress:  _memberIngress
	},
	{
		name:     "cilium-health"
		protocol: "tcp"
		ports:    [4240]
		ingress:  _memberIngress
	},
	{
		// Hubble Relay runs as a pod and reads flows from every node.
		name:     "hubble"
		protocol: "tcp"
		ports:    [4244]
		ingress:  list.Concat([_memberIngress, [{subnet: _podCIDR}]])
	},
	{
		name:     "cilium-vxlan"
		protocol: "udp"
		ports:    [8472]
		ingress:  _memberIngress
	},
]

// Applied by Talos while it bootstraps, so the cluster comes up with networking
// and GitOps. Regenerate the Cilium file with `cuenv t cilium`.
_ciliumManifest: string @embed(file=manifests/cilium.yaml, type=text)
_fluxSync:       string @embed(file=manifests/flux-sync.yaml, type=text)
// Match the Gateway API version to the one Cilium is built with.
_extraManifests: [
	"https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.3/experimental-install.yaml",
	"https://github.com/fluxcd/flux2/releases/download/v2.10.2/install.yaml",
]

// Sign-in with Academy. Academy adds the client_id claim only for people who
// hold a role for this client, so requiring it turns everyone else away.
_oidcArgs: {
	"oidc-issuer-url":      "https://id.rawkode.academy"
	"oidc-client-id":       "rawkode-cloud-kubectl"
	"oidc-username-claim":  "email"
	"oidc-username-prefix": "academy:"
	"oidc-groups-claim":    "groups"
	"oidc-groups-prefix":   "academy:"
	"oidc-required-claim":  "https://rawkode.academy/client_id=rawkode-cloud-kubectl"
}

let _prod = infrastructure.environments.production

// Where to connect for each node's Talos API.
_talosEndpoints: {
	for k, n in _controlPlanes {
		(k): [
			if len(_operatorCIDRs) > 0 {_prod.resources["control_plane_\(k)"].outputs.ipv4_address},
			n.ip,
		][0]
	}
}

_talosMachineSecrets: {
	certs: {
		etcd: {
			cert: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "etcd", "cert"], type: "string"}
			key:  schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "etcd", "key"], type: "string"}
		}
		k8s: {
			cert: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "k8s", "cert"], type: "string"}
			key:  schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "k8s", "key"], type: "string"}
		}
		k8s_aggregator: {
			cert: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "k8s_aggregator", "cert"], type: "string"}
			key:  schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "k8s_aggregator", "key"], type: "string"}
		}
		k8s_serviceaccount: {
			key: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "k8s_serviceaccount", "key"], type: "string"}
		}
		os: {
			cert: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "os", "cert"], type: "string"}
			key:  schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "os", "key"], type: "string"}
		}
	}
	cluster: {
		id:     schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["cluster", "id"], type: "string"}
		secret: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["cluster", "secret"], type: "string"}
	}
	secrets: {
		bootstrap_token:             schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["secrets", "bootstrap_token"], type: "string"}
		secretbox_encryption_secret: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["secrets", "secretbox_encryption_secret"], type: "string"}
	}
	trustdinfo: {
		token: schema.#Select & {from: _prod.resources.talos_secrets.outputs.machine_secrets, path: ["trustdinfo", "token"], type: "string"}
	}
}

_talosClientConfiguration: {
	ca_certificate:     schema.#Select & {from: _prod.resources.talos_secrets.outputs.client_configuration, path: ["ca_certificate"], type: "string"}
	client_certificate: schema.#Select & {from: _prod.resources.talos_secrets.outputs.client_configuration, path: ["client_certificate"], type: "string"}
	client_key:         schema.#Select & {from: _prod.resources.talos_secrets.outputs.client_configuration, path: ["client_key"], type: "string"}
}

_kubernetesClient: {
	for field in ["ca_certificate", "client_certificate", "client_key"] {
		(field): schema.#Select & {from: _prod.resources.kubeconfig.outputs.kubernetes_client_configuration, path: [field], type: "string"}
	}
}

infrastructure: {
	// Operator-run only. No infrastructure workflows on push or pull request.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
	}

	environments: production: {
		providers: {
			cloudflare: cloudflare_provider.#Provider
			hcloud:     hcloud_provider.#Provider
			netbird:    netbird_provider.#Provider
			talos:      talos_provider.#Provider
			infisical: infisical_provider.#Provider & {
				configuration: {
					host: "https://app.infisical.com"
					auth: universal: {}
				}
			}
		}

		data: {
			// Pre-uploaded via `cuenv -e production t talos-image`.
			talos_image: hcloud_image.#DataSource & {
				configuration: {
					with_selector:     "talos=\(_bootTalosVersion),arch=x86"
					with_architecture: "x86"
					most_recent:       true
				}
			}

			// Data-source ID bridges convert hcloud SDKv2 string resource IDs into
			// the numeric IDs required by consuming resource arguments.
			network_info: hcloud_network_data.#DataSource & {
				dependsOn: ["network"]
				configuration: name: _prod.resources.network.outputs.name
			}
			placement_group_info: hcloud_placement_group_data.#DataSource & {
				dependsOn: ["placement_group"]
				configuration: name: _prod.resources.placement_group.outputs.name
			}
			api_lb_info: hcloud_load_balancer_data.#DataSource & {
				dependsOn: ["api_lb"]
				configuration: name: _prod.resources.api_lb.outputs.name
			}

			for k, _ in _controlPlanes {
				"control_plane_info_\(k)": hcloud_server_data.#DataSource & {
					dependsOn: ["control_plane_\(k)"]
					configuration: name: _prod.resources["control_plane_\(k)"].outputs.name
				}
			}
			netbird_info: hcloud_server_data.#DataSource & {
				dependsOn: ["netbird"]
				configuration: name: _prod.resources.netbird.outputs.name
			}

			for k, node in _controlPlanes {
				"talos_config_cp\(k)": talos_machine_configuration.#DataSource & {
					configuration: {
						cluster_name:       _clusterName
						cluster_endpoint:   "https://\(_apiEndpointIP):6443"
						machine_type:       "controlplane"
						machine_secrets:    _talosMachineSecrets
						talos_version:      _bootTalosVersion
						kubernetes_version: _kubernetesVersion
						docs:               false
						examples:           false
						config_patches: [
							// Values Hetzner assigns: the public address, and the
							// private interface, which Talos does not configure itself.
							schema.#Format & {
								parts: [
									"machine:\n  certSANs: [\"", _prod.resources["control_plane_\(k)"].outputs.ipv4_address,
									"\"]\n  network:\n    interfaces:\n      - deviceSelector:\n          hardwareAddr: \"",
									_prod.resources["control_plane_net_\(k)"].outputs.mac_address,
									"\"\n        dhcp: true\n",
								]
							},
							yaml.Marshal({
								machine: {
									install: image: "factory.talos.dev/hcloud-installer/\(_talosSchematic):\(_talosVersion)"
									certSANs: [_apiEndpointIP, node.ip]
									kubelet: {
										nodeIP: validSubnets: ["\(node.ip)/32"]
									}
									features: {
										diskQuotaSupport: true
										kubePrism: {
											enabled: true
											port:    7445
										}
										hostDNS: {
											enabled:              true
											forwardKubeDNSToHost: true
										}
									}
								}
								cluster: {
									allowSchedulingOnControlPlanes: true
									network: {
										cni: name: "none"
										podSubnets:     [_podCIDR]
										serviceSubnets: ["10.96.0.0/12"]
									}
									proxy: disabled: true
									apiServer: {
										certSANs:  [_apiHost, _apiEndpointIP, node.ip]
										extraArgs: _oidcArgs
									}
									etcd: advertisedSubnets: ["\(node.ip)/32"]
									extraManifests: _extraManifests
									inlineManifests: [
										{name: "cilium", contents: _ciliumManifest},
										{name: "flux-sync", contents: _fluxSync},
									]
								}
							}),
							yaml.Marshal({
								apiVersion: "v1alpha1"
								kind:       "HostnameConfig"
								auto:       "off" // Talos generates a name otherwise, and rejects both.
								hostname:   node.name
							}),
							yaml.Marshal({
								apiVersion: "v1alpha1"
								kind:       "NetworkDefaultActionConfig"
								ingress:    "block"
							}),
							for r in _networkRules {
								yaml.Marshal({
									apiVersion: "v1alpha1"
									kind:       "NetworkRuleConfig"
									name:       r.name
									portSelector: {
										ports:    r.ports
										protocol: r.protocol
									}
									ingress: r.ingress
								})
							},
						]
					}
				}
			}

			talos_client_config: talos_client_configuration.#DataSource & {
				configuration: {
					cluster_name:         _clusterName
					client_configuration: _talosClientConfiguration
					endpoints:            [for k, _ in _controlPlanes {_talosEndpoints[k]}]
					nodes:                [for _, n in _controlPlanes {n.ip}]
				}
			}
		}

		resources: {
			talos_secrets: talos_machine_secrets.#Resource & {
				configuration: talos_version: _bootTalosVersion
			}

			talosconfig_secret: infisical_secret.#Resource & {
				configuration: {
					workspace_id: "6575a392d7a5ef0555ade86b"
					env_slug:     "production"
					folder_path:  "/projects/rawkode-cloud"
					name:         "TALOSCONFIG_YAML"
					value:        _prod.data.talos_client_config.outputs.talos_config
				}
			}

			// Admin certificate for emergencies. People sign in with kubeconfig.yaml.
			kubeconfig_secret: infisical_secret.#Resource & {
				configuration: {
					workspace_id: "6575a392d7a5ef0555ade86b"
					env_slug:     "production"
					folder_path:  "/projects/rawkode-cloud"
					name:         "KUBECONFIG_YAML"
					value: schema.#Format & {
						parts: [
							"apiVersion: v1\nkind: Config\ncurrent-context: \(_clusterName)\ncontexts:\n- name: \(_clusterName)\n  context: {cluster: \(_clusterName), user: admin}\nclusters:\n- name: \(_clusterName)\n  cluster:\n    server: https://\(_apiHost):6443\n    certificate-authority-data: ",
							_kubernetesClient.ca_certificate,
							"\nusers:\n- name: admin\n  user:\n    client-certificate-data: ", _kubernetesClient.client_certificate,
							"\n    client-key-data: ", _kubernetesClient.client_key, "\n",
						]
					}
				}
			}

			network: hcloud_network.#Resource & {
				configuration: {
					name:     "rawkode-cloud-\(_clusterName)"
					ip_range: _networkCIDR
				}
			}

			subnet: hcloud_network_subnet.#Resource & {
				configuration: {
					network_id:   _prod.data.network_info.outputs.id
					type:         "cloud"
					network_zone: _networkZone
					ip_range:     _subnetCIDR
				}
			}

			placement_group: hcloud_placement_group.#Resource & {
				configuration: {
					name: "rawkode-cloud-control-plane"
					type: "spread"
				}
			}

			firewall_control_plane: hcloud_firewall.#Resource & {
				configuration: {
					name:     "rawkode-cloud-control-plane"
					apply_to: [{label_selector: "role=control-plane,cluster=\(_clusterName)"}]
					rule:     list.Concat([_egressOnlyRules, _operatorRules])
				}
			}

			// NetBird only makes outbound connections.
			firewall_netbird: hcloud_firewall.#Resource & {
				configuration: {
					name:     "rawkode-cloud-netbird"
					apply_to: [{label_selector: "role=netbird,cluster=\(_clusterName)"}]
					rule:     _egressOnlyRules
				}
			}

			api_lb: hcloud_load_balancer.#Resource & {
				configuration: {
					name:               "rawkode-cloud-api"
					load_balancer_type: "lb11"
					location:           _location
				}
			}

			api_lb_network: hcloud_load_balancer_network.#Resource & {
				dependsOn: ["subnet"]
				configuration: {
					load_balancer_id:        _prod.data.api_lb_info.outputs.id
					subnet_id:               _prod.resources.subnet.outputs.id
					ip:                      _apiEndpointIP
					enable_public_interface: true
				}
			}

			// Not proxied: Cloudflare would end the TLS connection that client
			// certificates need.
			api_dns: cloudflare_dns_record.#Resource & {
				configuration: {
					zone_id: _zoneID
					name:    _apiHost
					type:    "A"
					content: _prod.resources.api_lb.outputs.ipv4
					ttl:     300
					proxied: false
				}
			}

			api_lb_service: hcloud_load_balancer_service.#Resource & {
				configuration: {
					load_balancer_id: _prod.resources.api_lb.outputs.id
					protocol:         "tcp"
					listen_port:      6443
					destination_port: 6443
					health_check: [{
						protocol: "tcp"
						port:     6443
						interval: 10
						timeout:  5
						retries:  3
					}]
				}
			}

			api_lb_target: hcloud_load_balancer_target.#Resource & {
				dependsOn: ["api_lb_network"]
				configuration: {
					type:             "label_selector"
					label_selector:   "role=control-plane,cluster=\(_clusterName)"
					load_balancer_id: _prod.data.api_lb_info.outputs.id
					use_private_ip:   true
				}
			}

			for k, node in _controlPlanes {
				"control_plane_\(k)": hcloud_server.#Resource & {
					// The firewall must exist first: until it is configured, a new
					// node accepts a configuration from anyone who can reach it.
					dependsOn: ["subnet", "firewall_control_plane"]
					configuration: {
						name:               node.name
						server_type:        _controlPlaneServerType
						location:           _location
						image:              schema.#Format & {parts: [_prod.data.talos_image.outputs.id]}
						placement_group_id: _prod.data.placement_group_info.outputs.id
						labels: {
							cluster:    _clusterName
							role:       "control-plane"
							managed_by: "cuenv"
						}
						// No user_data: pods could read the cluster's keys from the
						// metadata service, and any change would replace the server.
						delete_protection:  true
						rebuild_protection: true
					}
				}
				"control_plane_net_\(k)": hcloud_server_network.#Resource & {
					configuration: {
						server_id: _prod.data["control_plane_info_\(k)"].outputs.id
						subnet_id: _prod.resources.subnet.outputs.id
						ip:        node.ip
					}
				}
			}

			for k, node in _controlPlanes {
				"talos_\(k)": talos_machine.#Resource & {
					dependsOn: [
						"firewall_control_plane",
						"control_plane_net_\(k)",
						"netbird_net", "netbird_router", "netbird_subnet", "netbird_policy",
						if node.after != _|_ {"talos_\(node.after)"},
					]
					configuration: {
						node:                            _controlPlanes[k].ip
						endpoint:                        _talosEndpoints[k]
						client_configuration:            _talosClientConfiguration
						machine_configuration:           _prod.data["talos_config_cp\(k)"].outputs.machine_configuration
						image:                           "factory.talos.dev/hcloud-installer/\(_talosSchematic):\(_talosVersion)"
						drain_on_upgrade:                false // Needs a kubeconfig, which needs this node.
						ignore_kubernetes_upgrade_drift: true  // talos_cluster upgrades Kubernetes.
					}
				}
			}

			// Bootstraps etcd once, then upgrades Kubernetes when the version changes.
			cluster: talos_cluster.#Resource & {
				dependsOn: ["api_lb_service", "api_lb_target", for k, _ in _controlPlanes {"talos_\(k)"}]
				configuration: {
					node:                 _controlPlanes["01"].ip
					endpoint:             _talosEndpoints["01"]
					control_plane_nodes:  [for _, n in _controlPlanes {n.ip}]
					client_configuration: _talosClientConfiguration
					kubernetes_version:   "v\(_kubernetesVersion)"
				}
			}

			kubeconfig: talos_cluster_kubeconfig.#Resource & {
				dependsOn: ["cluster"]
				configuration: {
					node:                 _controlPlanes["01"].ip
					endpoint:             _talosEndpoints["01"]
					client_configuration: _talosClientConfiguration
				}
			}

			// Add people to this group in the NetBird dashboard.
			netbird_operators: netbird_group.#Resource & {
				configuration: name: "Rawkode Cloud operators"
			}
			netbird_routers: netbird_group.#Resource & {
				configuration: name: "Rawkode Cloud routers"
			}
			netbird_nodes: netbird_group.#Resource & {
				configuration: name: "Rawkode Cloud nodes"
			}

			// Works once, for a day. Replace it to rebuild the server.
			netbird_key: netbird_setup_key.#Resource & {
				configuration: {
					name:           "rawkode-cloud-\(_clusterName)"
					type:           "one-off"
					expiry_seconds: 86400
					auto_groups:    [_prod.resources.netbird_routers.outputs.id]
				}
			}

			// The private network, reached through the server below. The policy
			// decides who can use it.
			netbird_network: nb_network.#Resource & {
				configuration: name: "rawkode-cloud-\(_clusterName)"
			}
			netbird_router: nb_network_router.#Resource & {
				configuration: {
					network_id:  _prod.resources.netbird_network.outputs.id
					peer_groups: [_prod.resources.netbird_routers.outputs.id]
					masquerade:  true
				}
			}
			netbird_subnet: nb_network_resource.#Resource & {
				configuration: {
					name:       "rawkode-cloud-\(_clusterName)"
					network_id: _prod.resources.netbird_network.outputs.id
					address:    _subnetCIDR
					groups:     [_prod.resources.netbird_nodes.outputs.id]
				}
			}

			// The Kubernetes API is included for when its public address is down.
			netbird_policy: nb_policy.#Resource & {
				configuration: {
					name:    "Rawkode Cloud operators"
					enabled: true
					rule: [{
						name:          "Talos and Kubernetes APIs"
						action:        "accept"
						enabled:       true
						bidirectional: false
						protocol:      "tcp"
						ports:         ["50000", "6443"]
						sources:       [_prod.resources.netbird_operators.outputs.id]
						destinations:  [_prod.resources.netbird_nodes.outputs.id]
					}]
				}
			}

			netbird: hcloud_server.#Resource & {
				dependsOn: ["subnet", "firewall_netbird"]
				configuration: {
					name:        "rawkode-cloud-netbird"
					server_type: _netbirdServerType
					location:    _location
					image:       "ubuntu-24.04"
					labels: {
						cluster:    _clusterName
						role:       "netbird"
						managed_by: "cuenv"
					}
					user_data: schema.#Format & {
						parts: [_netbirdSetup, _prod.resources.netbird_key.outputs.key, "'\n"]
					}
				}
			}

			netbird_net: hcloud_server_network.#Resource & {
				configuration: {
					server_id: _prod.data.netbird_info.outputs.id
					subnet_id: _prod.resources.subnet.outputs.id
					ip:        _netbirdIP
				}
			}
		}
	}
}
