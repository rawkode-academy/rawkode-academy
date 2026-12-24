package tartan

// Specifications land only when an owner, or somebody with `reviews.approve`, approves them in a
// browser. Ticking off tasks and archiving don't need it. The rule covers this file too.
extensions: "reviews.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: approvals: [{
		paths: ["approvals.cue", "**/openspec/changes/**"]
		except: ["**/openspec/changes/*/tasks.md", "**/openspec/changes/archive/**"]
	}]
}
