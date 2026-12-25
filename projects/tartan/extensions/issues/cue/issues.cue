// Package issues is the settings schema of Issues (`issues.tartan.rawkode.academy`).
//
// A repository installs Issues by unifying its entry with #Extension:
//
//	extensions: "issues.tartan.rawkode.academy": issues.#Extension & {settings: properties: {
//		status: types.#Select & {options: ["todo", "doing", "done"]}
//	}}
//
// #Extension fixes the extension's id and the version this module packages, so
// the module version a repository depends on is the version it installs.
package issues

import "tartan.rawkode.academy/types"

// An installation of Issues on a repository.
#Extension: {
	id:       "issues.tartan.rawkode.academy"
	version:  "0.15.0"
	settings: #Settings
}

// Issues' settings.
#Settings: {
	// A project owns its current prefix and any it previously used in this repository.
	prefix?: string & =~"^[A-Z][A-Z0-9]{0,9}$"

	// Only on the repository's installation. Omitted scopes are off.
	closeFromCommits?: {
		repository?: bool
		projects?:   [...string & =~"^[a-z0-9][a-z0-9._-]{0,99}$"]
	}

	// The properties every issue of the repository may have, by name. Each
	// property records its own name, so another extension's configuration can
	// refer to the property itself (`settings.properties.status`) and CUE
	// checks the reference.
	properties: [Name=types.#Name]: types.#Property & {name: Name}
}
