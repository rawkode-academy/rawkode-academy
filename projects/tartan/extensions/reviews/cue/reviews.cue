// Package reviews is the settings schema of Reviews (`reviews.tartan.rawkode.academy`).
//
// Only an installation on the repository can hold files until they are approved, one on a
// project can't. Keep the rule in a root file of its own that the rule covers too:
//
//	extensions: "reviews.tartan.rawkode.academy": reviews.#Extension & {
//		settings: approvals: [{paths: ["approvals.cue", "**/openspec/changes/**"]}]
//	}
package reviews

import "list"

// An installation of Reviews.
#Extension: {
	id:       "reviews.tartan.rawkode.academy"
	version:  "0.2.0"
	settings: #Settings
}

// Files of the default branch that only change with an approval. In a path `**` is any number
// of directories, `*` any part of one name and `?` one character of it.
#Approval: {
	paths: [...string & !=""] & list.MinItems(1)
	// Those of `paths` that change without one.
	except?: [...string & !=""]
}

// Reviews' settings. While they hold anything else, every change to the default branch needs an
// approval.
#Settings: approvals?: [...#Approval]
