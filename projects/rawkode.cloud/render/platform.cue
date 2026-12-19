package render

import cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"

let meta = {name: "bootstrap", namespace: "flux-system"}
bootstrap: {
	apiVersion: "v1"
	kind:       "List"
	items: [
		{
			apiVersion: "source.toolkit.fluxcd.io/v1"
			kind:       "OCIRepository"
			metadata:   meta
			spec:       {url: cloud.production.gitops, ref: tag: "latest", interval: "5m"}
		},
		{
			apiVersion: "kustomize.toolkit.fluxcd.io/v1"
			kind:       "Kustomization"
			metadata:   meta
			spec: {
				sourceRef: {kind: "OCIRepository", name: meta.name}
				path:      "./"
				interval:  "5m"
				prune:     true
				wait:      true
				timeout:   "10m"
			}
		},
	]
}

// Apply only after Flux has installed the External Secrets CRDs.
store: {
	apiVersion: "external-secrets.io/v1"
	kind:       "ClusterSecretStore"
	metadata: name: "infisical"
	spec: {
		conditions: [{namespaces: ["tartan"]}]
		provider: infisical: {
			hostAPI: "https://app.infisical.com/api"
			auth: universalAuthCredentials: {
				for field in ["clientId", "clientSecret"] {
					(field): {name: "infisical-universal-auth", namespace: "external-secrets", key: field}
				}
			}
			secretsScope: {
				projectSlug:     "rawkode-academy"
				environmentSlug: "production"
				secretsPath:     "/projects/tartan"
				recursive:       false
			}
		}
	}
}
