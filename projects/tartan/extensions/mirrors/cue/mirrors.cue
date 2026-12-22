// Package mirrors is the settings schema of Mirrors (`mirrors.tartan.rawkode.academy`).
//
// It copies a whole repository, so install it there and not on a project:
//
//	extensions: "mirrors.tartan.rawkode.academy": mirrors.#Extension & {
//		settings: mirrors: github: url: "git@github.com:acme/web.git"
//	}
package mirrors

// An installation of Mirrors on a repository.
#Extension: {
	id:       "mirrors.tartan.rawkode.academy"
	version:  "0.1.1"
	settings: #Settings
}

// Mirrors' settings.
#Settings: {
	// The mirrors, by name: lower case letters, digits and "-". A mirror's deploy key goes by its
	// name, so renaming one means adding a new key to the remote.
	mirrors: [#Name]: #Mirror
}

#Name: =~"^[a-z][a-z0-9-]{0,31}$"

// A branch, or the start of some followed by "*".
#Branches: =~"^[^*:\\s]+[*]?$" | "*"

// One mirror. Its URL is all the network access the installation gets.
#Mirror: {
	// The remote, over SSH: "git@github.com:acme/web.git" or "ssh://git@host:2222/web.git".
	url: =~"^[A-Za-z0-9_][A-Za-z0-9._-]*@[A-Za-z0-9][A-Za-z0-9.-]*:[A-Za-z0-9_~][A-Za-z0-9._/~-]*$" | =~"^ssh://([A-Za-z0-9_][A-Za-z0-9._-]*@)?[A-Za-z0-9][A-Za-z0-9.-]*(:[0-9]{1,5})?/[A-Za-z0-9._/~-]+$"
	// How branches and tags are pushed:
	//
	//   - "fast-forward", unless named: branches only move forward. The mirror rejects a rebased
	//     branch and a moved tag, and nothing on it is overwritten or deleted.
	//   - "force-with-lease": rebased branches, moved tags and deletions are copied too, unless
	//     somebody else changed the branch or tag on the mirror.
	//   - "force": the mirror becomes an exact copy of these branches, whatever it holds.
	push?: "fast-forward" | "force-with-lease" | "force"
	// The branches to copy, only the default branch "main" unless named. An entry is a branch, or
	// the start of some followed by "*": "release/*", or "*" for every branch. Tags of commits on
	// these branches are copied too. Other branches and tags are left alone on the mirror.
	branches?: [...#Branches]
	// The remote's public host key, such as "ssh-ed25519 AAAA…", for a host other than GitHub,
	// GitLab, Bitbucket or Codeberg.
	host_key?: =~"^(ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp(256|384|521)) AAAA[A-Za-z0-9+/=]+$"
}
