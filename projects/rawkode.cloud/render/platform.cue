package render

import cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"

// The public platform revision covers all templates, chart and image pins,
// the store, and the exact identities and grants. No credential bytes.
let release = "2.15.0"
let imageTag = "v\(release)@sha256:6888f243e5f8f7592c6d7fae2a5547c9e33531441b47b53807b9093b25a00e31"
let ns = "warpgate-access"
let identity = {name: "observer", namespace: ns}
let role = "academy-observer"
let rbacGroup = "rbac.authorization.k8s.io"
let verbsRead = ["get", "list", "watch"]

platform: {
	chart: {
		version:    release
		sha256:     "ed94d41cc67e392ea45e370345eb491b0fdc21387f1aaaefcf8e2e6c85089e1d"
		kubernetes: cloud.production.versions.kubernetes
		values: {
			installCRDs: true
			image: tag: imageTag
			webhook: image: tag:        imageTag
			certController: image: tag: imageTag
			rbac: {
				aggregateToView:           false
				aggregateToEdit:           false
				aggregateToAdmin:          false
				serviceAccountTokenCreate: false
				servicebindings: create: false
			}
		}
	}
	namespace: {apiVersion: "v1", kind: "Namespace", metadata: name: "external-secrets"}
	observer: [
		{apiVersion: "v1", kind: "Namespace", metadata: name: ns},
		{apiVersion: "v1", kind: "ServiceAccount", metadata: identity, automountServiceAccountToken: false},
		{
			apiVersion: "\(rbacGroup)/v1"
			kind:       "ClusterRole"
			metadata: name: role
			rules: [
				{apiGroups: [""], resources: ["nodes", "namespaces", "pods", "services", "events", "persistentvolumeclaims"], verbs: verbsRead},
				{apiGroups: ["apps"], resources: ["daemonsets", "deployments", "replicasets", "statefulsets"], verbs: verbsRead},
			]
		},
		{
			apiVersion: "\(rbacGroup)/v1"
			kind:       "ClusterRoleBinding"
			metadata: name: role
			roleRef:  {apiGroup: rbacGroup, kind: "ClusterRole", name: role}
			subjects: [identity & {kind: "ServiceAccount"}]
		},
	]
	store: {
		apiVersion: "external-secrets.io/v1"
		kind:       "ClusterSecretStore"
		metadata: name: "infisical"
		spec: {
			refreshInterval: "1m"
			conditions:      [{namespaces: ["tartan"]}]
			provider: infisical: {
				hostAPI: "https://app.infisical.com/api"
				auth: universalAuthCredentials: {
					for field in ["clientId", "clientSecret"] {
						(field): {name: "infisical-universal-auth", namespace: "external-secrets", key: field}
					}
				}
				secretsScope: {
					projectSlug:            "rawkode-academy"
					environmentSlug:        "production"
					secretsPath:            "/projects/tartan"
					recursive:              false
					expandSecretReferences: false
				}
			}
		}
	}
}
