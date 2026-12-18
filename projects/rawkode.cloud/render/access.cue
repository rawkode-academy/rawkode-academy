package render

import cloud "github.com/rawkode-academy/rawkode-academy/projects/rawkode.cloud/model:cloud"

let site = cloud.production
let auth = site.academy
let gateway = site.warpgate
let contextName = gateway.target

kubeconfig: {
	apiVersion:        "v1"
	kind:              "Config"
	"current-context": contextName
	contexts:          [{name: contextName, context: {cluster: contextName, user: "academy"}}]
	clusters: [{
		name: contextName
		// Use the operating system trust store for the gateway's public certificate.
		cluster: server: "https://\(gateway.host):\(gateway.port)/\(gateway.target)"
	}]
	users: [{
		name: "academy"
		user: exec: {
			apiVersion:      "client.authentication.k8s.io/v1"
			command:         "kubectl"
			interactiveMode: "IfAvailable"
			args: [
				"oidc-login", "get-token",
				"--oidc-issuer-url=\(auth.issuer)",
				"--oidc-client-id=\(auth.client)",
				"--listen-address=127.0.0.1:18000",
				"--oidc-redirect-url=\(auth.redirect)",
				"--oidc-pkce-method=S256",
				"--token-cache-storage=keyring",
			]
		}
	}]
}
