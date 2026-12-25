// Package pulls is the settings schema of Pull requests (`pulls.tartan.rawkode.academy`).
//
// It works on a whole repository, so install it there and not on a project:
//
//	extensions: "pulls.tartan.rawkode.academy": pulls.#Extension & {settings: strategies: ["rebase"]}
package pulls

import "list"

// An installation of Pull requests on a repository.
#Extension: {
	id:       "pulls.tartan.rawkode.academy"
	version:  "0.6.0"
	settings: #Settings
}

// How a pull request's commits reach its base branch. `rebase` replays each commit, and moves
// the base straight to the branch when it only has to fast-forward; `squash` makes one commit;
// `fast_forward` refuses a branch that is behind.
#Strategy: "rebase" | "squash" | "fast_forward"

// A pipeline of a cuenv project, such as {project: "web", pipeline: "test"}.
#Check: {
	project:  string & !=""
	pipeline: string & !=""
}

// Pull requests' settings.
#Settings: {
	// The branch a new pull request targets unless it names another.
	base?: string & !=""
	// The strategies people may choose from, the first being the usual one.
	strategies?: [...#Strategy] & list.MinItems(1) & list.UniqueItems()
	// Whether landing a pull request deletes its branch.
	delete_branch?: bool
	// Branches that only a pull request moves, such as "main". A push to one is refused.
	protected?: [...string & !=""] & list.UniqueItems()
	// The CI pipelines that must pass on a pull request's commit before it lands on a protected
	// branch. The cuenv project and pipeline must run on Tartan CI for every branch.
	checks?: [...#Check]
	// Whether people who administer the forge may push to a protected branch anyway. An agent
	// signed in through MCP never holds that right.
	admins_may_push?: bool
	// Enable only after verifying the notes writer and reconciling opening records.
	mcp_openings_in_notes?: bool
}
