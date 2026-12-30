package cuenv

import "github.com/cuenv/cuenv/schema"

schema.#Project

name:        "infrastructure-login-check"
displayName: "Login check"

// Nothing here deploys, so the job gets no Cloudflare account or token.
_ownEnvironment:     true
_ownCloudflareToken: true
_ciSkipBunWorkspace: true

// A runner need not have curl or jq, so both come from a nixpkgs revision
// pinned by commit and NAR hash.
let _nixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

let _t = tasks

// Proves that a Tartan job in the production environment can sign in to
// Infisical and read a secret, before any deploy depends on it. The value is a
// public test sentence that infrastructure/bootstrap writes. Started by hand.
ci: pipelines: check: {
	providers:   ["tartan"]
	environment: "production"
	when: manual: true
	tasks: [_t.check]
}

// cuenv runs the command from the repository root, with the job's identity.
env: environment: production: LOGIN_CHECK: schema.#ExecSecret & {
	command: "nix"
	args: [
		"shell", _nixpkgs + "#curl", _nixpkgs + "#jq", "-c",
		"sh", "infrastructure/login-check/infisical-secret.sh",
		// The github-actions identity, which also trusts Tartan's production
		// jobs on main (infrastructure/bootstrap). The ID is not a secret.
		"c02be854-f169-4af3-a304-2fa967ffe879",
		"/projects/login-check",
		"LOGIN_CHECK",
	]
}

tasks: check: schema.#Task & {
	description: "Compare the test secret read from Infisical with its known value"
	hermetic:    false
	command:     "sh"
	args: ["-c", """
		if [ "$LOGIN_CHECK" != "this job may read production secrets" ]; then
		  echo "Infisical answered, but not with the test value"
		  exit 1
		fi
		echo "Signed in to Infisical and read the test value"
		"""]
}
