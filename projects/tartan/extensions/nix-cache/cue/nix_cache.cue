// Package nix_cache is the settings schema of Nix cache (`nix-cache.tartan.rawkode.academy`).
//
// A repository has one cache, so install it there and not on a project:
//
//	extensions: "nix-cache.tartan.rawkode.academy": nix_cache.#Extension & {
//		settings: push: branches: ["main"]
//	}
package nix_cache

// An installation of Nix cache on a repository.
#Extension: {
	id:       "nix-cache.tartan.rawkode.academy"
	version:  "0.2.0"
	settings: #Settings
}

// Nix cache's settings.
#Settings: {
	// The branches whose builds may push packages, each by its whole name. No build may unless named:
	// what a branch builds is up to whoever pushed it, and everyone trusts the cache's key.
	push?: branches?: [...=~"^[^*:\\s]+$"]
}
