/**
 * The icon a contribution names, from the web's own set. Manifests name icons as GitHub's
 * Octicons do (`issue-opened`, `project`, `beaker`); a name the web does not draw shows as a
 * puzzle piece.
 */

import type { IconName } from "../components/ui/Icon.vue";

const KNOWN: Record<string, IconName> = {
	"issue-opened": "issue-open",
	"issue-open": "issue-open",
	"issue-closed": "issue-closed",
	project: "board",
	"project-roadmap": "board",
	table: "board",
	board: "board",
	beaker: "sandbox",
	gear: "settings",
	settings: "settings",
	terminal: "terminal",
	inbox: "inbox",
	search: "search",
	repo: "repo",
	key: "key",
	lock: "lock",
	person: "user",
	people: "user",
	eye: "eye",
	download: "download",
	link: "external",
	"link-external": "external",
	"git-commit": "signature",
	verified: "signature",
	plus: "plus",
	check: "check",
	x: "x",
	alert: "alert",
	"arrow-left": "arrow-left",
	"chevron-right": "chevron-right",
	"chevron-down": "chevron-down",
	sync: "refresh",
	refresh: "refresh",
	"move-to-end": "move",
	"arrow-right": "move",
	"git-branch": "repo",
	"git-pull-request": "pull",
	tag: "tag",
	"git-merge": "merged",
	organization: "org",
	copy: "copy",
	comment: "comment",
	"comment-discussion": "comment",
	workflow: "play",
	play: "play",
	"circle-dashed": "circle-dashed",
	skip: "minus",
};

export const iconFor = (name: string | null | undefined): IconName => (name && KNOWN[name]) || "puzzle";
