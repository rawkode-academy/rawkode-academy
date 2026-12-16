// Package adr is the settings schema of Decisions (`adr.tartan.rawkode.academy`).
//
// Decisions shows a repository's architecture decision records: numbered
// Markdown files such as docs/adr/0007-use-postgres.md, each with a status,
// owners and a date in its front matter (MADR) or its headings (adr-tools).
//
//	extensions: "adr.tartan.rawkode.academy": adr.#Extension & {
//		settings: path: "docs/decisions"
//	}
package adr

import "list"

// An installation of Decisions on a repository or project.
#Extension: {
	id:      "adr.tartan.rawkode.academy"
	version: "0.1.0"

	settings: #Settings
}

#Settings: {
	// The directory holding the records, relative to the installation: the
	// repository root, or the project root for a project installation. When
	// unset, the first of docs/adr, docs/decisions, doc/adr,
	// docs/architecture/decisions, adr and decisions that exists is used.
	path?: string & =~"^[^/]" & !~"(^|/)\\.\\.?(/|$)"

	// The statuses a record may have, in lifecycle order. A record with
	// another status is shown as unknown. Defaults to MADR's proposed,
	// accepted, rejected, deprecated and superseded.
	statuses?: [...#Status] & list.MinItems(1)

	// Flag records that name no owner (decision-makers, deciders or owner).
	requireOwner?: bool
}

#Status: {
	value:  string & =~"^[a-z][a-z0-9-]*$"
	label?: string
	tone?:  "neutral" | "info" | "success" | "warning" | "danger" | "muted"
}
