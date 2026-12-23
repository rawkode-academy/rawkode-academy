@extern(embed)

package cuenv

import (
	"encoding/base64"
	"encoding/json"
	"encoding/yaml"
	"list"

	"github.com/cuenv/cuenv/schema"
	"registry.terraform.io/cloudflare/cloudflare:cloudflare_provider"
	"registry.terraform.io/cloudflare/cloudflare/resources/cloudflare_dns_record"
	"registry.terraform.io/infisical/infisical:infisical_provider"
	"registry.terraform.io/infisical/infisical/resources/infisical_identity_kubernetes_auth"
	"registry.terraform.io/infisical/infisical/resources/infisical_project_role"
	"registry.terraform.io/infisical/infisical/resources/infisical_project_scoped_identity"
	"registry.terraform.io/infisical/infisical/resources/infisical_secret"
	"registry.terraform.io/netbirdio/netbird:netbird_provider"
	"registry.terraform.io/netbirdio/netbird/resources/netbird_group"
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

// Bump these to upgrade. One node is upgraded at a time.
_talosVersion:      "v1.13.14"
_kubernetesVersion: "1.36.8"

_podCIDR: "10.244.0.0/16"
_zoneID:  "74966f6182319530ff6e643516300350" // rawkode.cloud

// Applied by Talos while it bootstraps, so the cluster comes up with networking
// and GitOps. Regenerate the Cilium file with `cuenv t cilium`.
_ciliumManifest: string @embed(file=manifests/cilium.yaml, type=text)
_fluxSync:       string @embed(file=manifests/flux-sync.yaml, type=text)
_kubeconfig:     _      @embed(file=kubeconfig.yaml)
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

_netbirdDomain: "rka.internal" // Set in the NetBird account

// Public addresses allowed to use the Talos API without NetBird. Set them in
// operator.cue, which Git ignores.
_operatorCIDRs: *[] | [...string]
// The nodes to reach on their public address then. Empty means all of them.
_operatorNodes: *[] | [...string]

_infisical: {
	projectId:   "6575a392d7a5ef0555ade86b"
	environment: "production"
	// The only folders the cluster can read. gitops/config/secrets.yaml lists the namespaces
	// that may ask for them.
	clusterReads: ["/projects/tartan"]
}

// The cluster, on Scaleway Elastic Metal.
_scaleway: {
	clusterName: "scaleway"
	apiHost:     "kubernetes.rawkode.cloud"
	// The address before 2026-12-23. The API still answers there and accepts service account
	// tokens issued under it. Remove it once nothing uses it.
	oldApiHost: "kubernetes.scaleway.rawkode.cloud"

	// Fixed when the cluster was created: changing it regenerates the nodes' configuration.
	bootTalosVersion: "v1.13.14"

	// Extensions: siderolabs/amd-ucode and siderolabs/netbird. Keep it the same
	// as in scripts/scaleway-install.sh.
	talosSchematic: "93d1d036e8f4651323cbcb6cf28f1811a0111e7ccb7ec1194cf4599593039230"
	installer:      "factory.talos.dev/metal-installer/\(talosSchematic):\(_talosVersion)"

	// Ordered in the Scaleway console, attached to the private network with
	// scripts/scaleway-network.sh, which prints the VLAN, and installed and joined
	// with scripts/scaleway-join.sh, which reads this list. Nodes use private addresses between them.
	controlPlanes: {
		// EM-A610R-NVMe, server c8f6cc6d-05c6-451a-9c2e-e16a54693944 in fr-par-1
		"01": {name: "rawkode-cloud-control-plane-01", publicIP: "62.210.216.250", ip: "10.78.0.11", mac: "d8:5e:d3:49:98:9c", vlan: 2347}
		// EM-A610R-NVMe, server fd8fbd1e-e4bb-4dd0-bb4d-65d10f4d3c63 in fr-par-1
		// `after` makes configuration changes and upgrades roll one node at a time.
		"02": {name: "rawkode-cloud-control-plane-02", publicIP: "62.210.216.237", ip: "10.78.0.12", mac: "d8:5e:d3:49:91:5c", vlan: 2347, after: "01"}
		// EM-A610R-NVMe, server d4aa99df-feab-49f7-b000-d8190334bd6c in fr-par-1
		"03": {name: "rawkode-cloud-control-plane-03", publicIP: "62.210.172.131", ip: "10.78.0.13", mac: "d8:5e:d3:49:99:ec", vlan: 2347, after: "02"}
	}

	// The Talos API is reached over NetBird, or on the public address when
	// operator.cue lists yours. A node's first apply needs operator.cue, because
	// NetBird only starts once the node has its configuration.
	endpoints: {
		for k, n in controlPlanes {
			(k): [
				if len(_operatorCIDRs) > 0 && (len(_operatorNodes) == 0 || list.Contains(_operatorNodes, k)) {n.publicIP},
				"\(n.name).\(_netbirdDomain)",
			][0]
		}
	}

	memberIngress: [for _, n in controlPlanes {subnet: "\(n.ip)/32"}]

	// Elastic Metal has no firewall in front of it, so this one is all there is.
	networkRules: [
		{name: "web", protocol: "tcp", ports: [80, 443], ingress: [{subnet: "0.0.0.0/0"}]},
		{name: "kubernetes", protocol: "tcp", ports: [6443], ingress: [{subnet: "0.0.0.0/0"}]},
		{
			name:     "talos"
			protocol: "tcp"
			ports:    [50000]
			// 100.64.0.0/10 is NetBird. Its policy decides which peers get here.
			ingress: list.Concat([[{subnet: "100.64.0.0/10"}], memberIngress, [for c in _operatorCIDRs {subnet: c}]])
		},
		{name: "members", protocol: "tcp", ports: [50001, 10250], ingress: memberIngress},
		{name: "etcd", protocol: "tcp", ports: [2379, 2380], ingress: memberIngress},
		{name: "cilium-health", protocol: "tcp", ports: [4240], ingress: memberIngress},
		{name: "hubble", protocol: "tcp", ports: [4244], ingress: list.Concat([memberIngress, [{subnet: _podCIDR}]])},
		{name: "cilium-vxlan", protocol: "udp", ports: [8472], ingress: memberIngress},
	]

	clientConfiguration: {
		for field in ["ca_certificate", "client_certificate", "client_key"] {
			(field): schema.#Select & {from: _scw.resources.talos_secrets.outputs.client_configuration, path: [field], type: "string"}
		}
	}
	kubernetesClient: {
		for field in ["ca_certificate", "client_certificate", "client_key"] {
			(field): schema.#Select & {from: _scw.resources.kubeconfig.outputs.kubernetes_client_configuration, path: [field], type: "string"}
		}
	}

	// Rebuilt field by field from the Talos provider's output.
	machineSecrets: {
		certs: {
			for name in ["etcd", "k8s", "k8s_aggregator", "os"] {
				(name): {
					for part in ["cert", "key"] {
						(part): schema.#Select & {from: _scw.resources.talos_secrets.outputs.machine_secrets, path: ["certs", name, part], type: "string"}
					}
				}
			}
			k8s_serviceaccount: key: schema.#Select & {from: _scw.resources.talos_secrets.outputs.machine_secrets, path: ["certs", "k8s_serviceaccount", "key"], type: "string"}
		}
		cluster: {
			for field in ["id", "secret"] {
				(field): schema.#Select & {from: _scw.resources.talos_secrets.outputs.machine_secrets, path: ["cluster", field], type: "string"}
			}
		}
		secrets: {
			for field in ["bootstrap_token", "secretbox_encryption_secret"] {
				(field): schema.#Select & {from: _scw.resources.talos_secrets.outputs.machine_secrets, path: ["secrets", field], type: "string"}
			}
		}
		trustdinfo: token: schema.#Select & {from: _scw.resources.talos_secrets.outputs.machine_secrets, path: ["trustdinfo", "token"], type: "string"}
	}
}

let _scw = infrastructure.environments.production

infrastructure: {
	// Operator-run only. No infrastructure workflows on push or pull request.
	state: s3: {
		bucket:          "cuenv-state"
		region:          "auto"
		endpoint:        "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com"
		accessKeyId:     schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/username"}
		secretAccessKey: schema.#OnePasswordRef & {ref: "op://sa.rawkode.academy/cuenv-state/password"}
	}
}

infrastructure: environments: production: {
	providers: {
		cloudflare: cloudflare_provider.#Provider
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
		for k, node in _scaleway.controlPlanes {
			"talos_config_\(k)": talos_machine_configuration.#DataSource & {
				configuration: {
					cluster_name:       _scaleway.clusterName
					cluster_endpoint:   "https://\(_scaleway.apiHost):6443"
					machine_type:       "controlplane"
					machine_secrets:    _scaleway.machineSecrets
					talos_version:      _scaleway.bootTalosVersion
					kubernetes_version: _kubernetesVersion
					docs:               false
					examples:           false
					config_patches: [
						yaml.Marshal({
							machine: {
								install: {
									disk:  "/dev/nvme0n1"
									image: _scaleway.installer
								}
								certSANs: [node.publicIP, node.ip, "\(node.name).\(_netbirdDomain)"]
								network: interfaces: [{
									// VLAN interfaces share the card's MAC address, so match only the card.
									deviceSelector: {hardwareAddr: node.mac, physical: true}
									dhcp:           true
									vlans: [{
										vlanId:    node.vlan
										addresses: ["\(node.ip)/24"]
									}]
								}]
								// Not the public or NetBird address.
								kubelet: nodeIP: validSubnets: ["\(node.ip)/32"]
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
									certSANs: [_scaleway.apiHost, _scaleway.oldApiHost, node.publicIP, node.ip]
									extraArgs: {
										_oidcArgs

										// Talos sets both to the cluster's address. New tokens use the first.
										"service-account-issuer": ["https://\(_scaleway.apiHost):6443", "https://\(_scaleway.oldApiHost):6443"]
										"api-audiences":          "https://\(_scaleway.apiHost):6443,https://\(_scaleway.oldApiHost):6443"
									}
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
							auto:       "off"
							hostname:   node.name
						}),
						schema.#Format & {
							parts: [
								"apiVersion: v1alpha1\nkind: ExtensionServiceConfig\nname: netbird\nenvironment:\n  - NB_HOSTNAME=\(node.name)\n  - NB_SETUP_KEY=",
								_scw.resources["netbird_key_\(k)"].outputs.key,
								"\n",
							]
						},
						// The whole second disk, for volumes that stay on their node (gitops/storage.yaml).
						yaml.Marshal({
							apiVersion: "v1alpha1"
							kind:       "UserVolumeConfig"
							name:       "local-path-provisioner"
							provisioning: {
								diskSelector: match: "!system_disk"
								minSize: "100GB"
								grow:    true
							}
						}),
						// Names the identity External Secrets signs in to Infisical as. The ID is no
						// secret, but the store only takes it from one.
						schema.#Format & {
							parts: [
								"cluster:\n  inlineManifests:\n    - name: infisical-identity\n      contents: |\n        apiVersion: v1\n        kind: Namespace\n        metadata:\n          name: external-secrets\n        ---\n        apiVersion: v1\n        kind: Secret\n        metadata:\n          name: infisical-identity\n          namespace: external-secrets\n        stringData:\n          identityId: ",
								_scw.resources.cluster_identity.outputs.id,
								"\n",
							]
						},
						yaml.Marshal({
							apiVersion: "v1alpha1"
							kind:       "NetworkDefaultActionConfig"
							ingress:    "block"
						}),
						for r in _scaleway.networkRules {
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
				cluster_name:         _scaleway.clusterName
				client_configuration: _scaleway.clientConfiguration
				endpoints:            [for _, n in _scaleway.controlPlanes {"\(n.name).\(_netbirdDomain)"}]
				nodes:                [for _, n in _scaleway.controlPlanes {n.ip}]
			}
		}
	}

	resources: {
		talos_secrets: talos_machine_secrets.#Resource & {
			configuration: talos_version: _scaleway.bootTalosVersion
		}

		for k, node in _scaleway.controlPlanes {
			// Not proxied: Cloudflare would end the TLS connection that client
			// certificates need. One record per node.
			"kubernetes_dns_\(k)": cloudflare_dns_record.#Resource & {
				configuration: {
					zone_id: _zoneID
					name:    _scaleway.apiHost
					type:    "A"
					content: node.publicIP
					ttl:     300
					proxied: false
				}
			}
			"api_dns_\(k)": cloudflare_dns_record.#Resource & {
				configuration: {
					zone_id: _zoneID
					name:    _scaleway.oldApiHost
					type:    "A"
					content: node.publicIP
					ttl:     300
					proxied: false
				}
			}

			// Works once, for a day. The node keeps its NetBird identity on disk.
			"netbird_key_\(k)": netbird_setup_key.#Resource & {
				configuration: {
					name:           node.name
					type:           "one-off"
					expiry_seconds: 86400
					auto_groups:    [_scw.resources.netbird_nodes.outputs.id]
				}
			}

			"talos_\(k)": talos_machine.#Resource & {
				dependsOn: ["kubernetes_dns_\(k)", "api_dns_\(k)", "netbird_policy", if node.after != _|_ {"talos_\(node.after)"}]
				configuration: {
					node:                            _scaleway.controlPlanes[k].publicIP
					endpoint:                        _scaleway.endpoints[k]
					client_configuration:            _scaleway.clientConfiguration
					machine_configuration:           _scw.data["talos_config_\(k)"].outputs.machine_configuration
					image:                           _scaleway.installer
					drain_on_upgrade:                false // Needs a kubeconfig, which needs this node.
					ignore_kubernetes_upgrade_drift: true  // talos_cluster upgrades Kubernetes.
				}
			}
		}

		cluster: talos_cluster.#Resource & {
			dependsOn: [for k, _ in _scaleway.controlPlanes {"talos_\(k)"}]
			configuration: {
				node:                 _scaleway.controlPlanes["01"].ip
				endpoint:             _scaleway.endpoints["01"]
				control_plane_nodes:  [for _, n in _scaleway.controlPlanes {n.ip}]
				client_configuration: _scaleway.clientConfiguration
				kubernetes_version:   "v\(_kubernetesVersion)"
			}
		}

		kubeconfig: talos_cluster_kubeconfig.#Resource & {
			dependsOn: ["cluster"]
			configuration: {
				node:                 _scaleway.controlPlanes["01"].ip
				endpoint:             _scaleway.endpoints["01"]
				client_configuration: _scaleway.clientConfiguration
			}
		}

		// What the cluster can read from Infisical.
		cluster_role: infisical_project_role.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "Rawkode Cloud"
				slug:       "rawkode-cloud"
				permissions_v2: [
					for path in _infisical.clusterReads {
						subject: "secrets"
						action:  ["describeSecret", "readValue"]
						conditions: json.Marshal({
							environment: "$eq": _infisical.environment
							secretPath: "$eq":  path
						})
					},
				]
			}
		}
		cluster_identity: infisical_project_scoped_identity.#Resource & {
			configuration: {
				project_id: _infisical.projectId
				name:       "rawkode-cloud"
				roles:      [{role_slug: _scw.resources.cluster_role.outputs.slug}]
			}
		}
		// Infisical asks the cluster's API who a token belongs to, and lets in only the service
		// account External Secrets uses for this.
		cluster_login: infisical_identity_kubernetes_auth.#Resource & {
			dependsOn: [for k, _ in _scaleway.controlPlanes {"talos_\(k)"}]
			configuration: {
				identity_id:                   _scw.resources.cluster_identity.outputs.id
				kubernetes_host:               "https://\(_scaleway.apiHost):6443"
				kubernetes_ca_certificate:     "\(base64.Decode(null, _kubeconfig.clusters[0].cluster["certificate-authority-data"]))"
				token_reviewer_mode:           "api"
				allowed_namespaces:            ["external-secrets"]
				allowed_service_account_names: ["infisical"]
				access_token_ttl:              3600
				access_token_max_ttl:          3600
			}
		}

		talosconfig_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  "/projects/rawkode-cloud"
				name:         "SCALEWAY_TALOSCONFIG_YAML"
				value:        _scw.data.talos_client_config.outputs.talos_config
			}
		}

		// Admin certificate for emergencies. People sign in with kubeconfig.yaml.
		kubeconfig_secret: infisical_secret.#Resource & {
			configuration: {
				workspace_id: _infisical.projectId
				env_slug:     _infisical.environment
				folder_path:  "/projects/rawkode-cloud"
				name:         "SCALEWAY_KUBECONFIG_YAML"
				value: schema.#Format & {
					parts: [
						"apiVersion: v1\nkind: Config\ncurrent-context: \(_scaleway.clusterName)\ncontexts:\n- name: \(_scaleway.clusterName)\n  context: {cluster: \(_scaleway.clusterName), user: admin}\nclusters:\n- name: \(_scaleway.clusterName)\n  cluster:\n    server: https://\(_scaleway.apiHost):6443\n    certificate-authority-data: ",
						_scaleway.kubernetesClient.ca_certificate,
						"\nusers:\n- name: admin\n  user:\n    client-certificate-data: ", _scaleway.kubernetesClient.client_certificate,
						"\n    client-key-data: ", _scaleway.kubernetesClient.client_key, "\n",
					]
				}
			}
		}

		// Add people's computers to this group in the NetBird dashboard.
		netbird_operators: netbird_group.#Resource & {
			configuration: name: "Rawkode Cloud operators"
		}
		netbird_nodes: netbird_group.#Resource & {
			configuration: name: "Rawkode Cloud Scaleway nodes"
		}
		netbird_policy: nb_policy.#Resource & {
			configuration: {
				name:    "Rawkode Cloud Scaleway operators"
				enabled: true
				rule: [{
					name:          "Talos and Kubernetes APIs"
					action:        "accept"
					enabled:       true
					bidirectional: false
					protocol:      "tcp"
					ports:         ["50000", "6443"]
					sources:       [_scw.resources.netbird_operators.outputs.id]
					destinations:  [_scw.resources.netbird_nodes.outputs.id]
				}]
			}
		}
	}
}
