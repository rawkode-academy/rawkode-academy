// Package nix_cache is the settings schema of Nix cache (`nix-cache.tartan.rawkode.academy`).
//
// A repository has one cache, so install it there and not on a project:
//
//	extensions: "nix-cache.tartan.rawkode.academy": nix_cache.#Extension
package nix_cache

// An installation of Nix cache on a repository.
#Extension: {
	id:       "nix-cache.tartan.rawkode.academy"
	version:  "0.1.0"
	settings: #Settings
}

// Nix cache has no settings.
#Settings: {}
