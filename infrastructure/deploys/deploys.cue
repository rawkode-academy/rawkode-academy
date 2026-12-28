// What a project's deploy needs when it runs on Tartan instead of GitHub. Not in
// the root env.cue, which is an input of every GitHub workflow: changing that
// file starts all of them.
package deploys

import "github.com/cuenv/cuenv/schema"

// A runner need not have curl or jq, so both come from a nixpkgs revision
// pinned by commit and NAR hash.
let _nixpkgs = "github:NixOS/nixpkgs/5845f98838c97f955775009bea141c8e442b692c?narHash=sha256-9VCZAHS3oQT7vzDKhjNkBHUmtvBx/83xRaDsR0+qYyc="

// A secret in Infisical, read with the job's own identity. Only a Tartan job in
// the production environment on main gets one.
#Secret: schema.#ExecSecret & {
	#folder: string
	#name:   string
	command: "nix"
	args: [
		"shell", _nixpkgs + "#curl", _nixpkgs + "#jq", "-c",
		"sh", "infrastructure/login-check/infisical-secret.sh",
		// The github-actions identity, which also trusts Tartan's production
		// jobs on main (infrastructure/bootstrap). The ID is not a secret.
		"c02be854-f169-4af3-a304-2fa967ffe879",
		#folder,
		#name,
	]
}

// The files outside a project that decide what its deploy with in-workspace.sh puts live, as
// module paths. Not the CUE and package.json of other projects: the script reads those too, but
// they can only make it fail, and the repository's checks fail on them as well.
#WorkspaceFiles: [
	"bun.lock",
	"package.json",
	"infrastructure/deploys/in-workspace.sh",
	"infrastructure/login-check/infisical-secret.sh",
]

// The production environment of a Worker: the Cloudflare account, and the
// Workers token that infrastructure/bootstrap copies from 1Password. A project
// that uses it sets _ownEnvironment and _ownCloudflareToken, so that nothing is
// read from 1Password, which a Tartan job can't reach.
#Worker: {
	CLOUDFLARE_ACCOUNT_ID: "0aeb879de8e3cdde5fb3d413025222ce"
	CLOUDFLARE_API_TOKEN: #Secret & {#folder: "/projects/deploys", #name: "CLOUDFLARE_API_TOKEN"}
}
