/**
 * The files and commands that configure a new repository: a CUE module importing the types,
 * Issues and Kanban modules the forge serves, a `tartan.cue` installing both extensions, and
 * the shell steps to check it with `cue` and push it. The forge applies exactly what
 * `cue export` of the root package `tartan` gives, so what a person sees locally is what the
 * forge installs.
 */

import { joinPath } from "./paths.ts";

/** The module versions the example pins. */
export const MODULE_VERSIONS = {
	types: "v0.2.1",
	issues: "v0.15.0",
	kanban: "v0.4.8",
} as const;

/** `cue.mod/module.cue` for a repository. */
export const moduleCue = (org: string, repo: string): string =>
	`module: "tartan.example/${joinPath(org, repo)}"
language: version: "v0.14.1"
deps: {
	"tartan.rawkode.academy/types@v0": v:  "${MODULE_VERSIONS.types}"
	"tartan.rawkode.academy/issues@v0": v: "${MODULE_VERSIONS.issues}"
	"tartan.rawkode.academy/kanban@v0": v: "${MODULE_VERSIONS.kanban}"
}
`;

// As in the Academy monorepo, these entries use the forge catalogue directly.
const deliveryExtensions = `
// Ask for a decision on a pushed commit.
extensions: "reviews.tartan.rawkode.academy": {version: "0.1.0", settings: {}}

// Track issues, reviews and releases together.
extensions: "delivery.tartan.rawkode.academy": {version: "0.1.0", settings: {}}
`;

/** Issues and a board, with optional commit reviews and delivery tracking. */
export const tartanCue = (includeDelivery = false): string =>
	`package tartan

import (
	"tartan.rawkode.academy/types"
	"tartan.rawkode.academy/issues"
	"tartan.rawkode.academy/kanban"
)

let props = extensions."issues.tartan.rawkode.academy".settings.properties

extensions: "issues.tartan.rawkode.academy": issues.#Extension & {
	settings: properties: {
		status: types.#Select & {
			label: "Status"

			options: ["todo", "doing", "review", "done"]
			labels: {
				todo:   "To do"
				doing:  "In progress"
				review: "In review"
				done:   "Done"
			}
			default: "todo"
		}
		priority: types.#Select & {
			label: "Priority"

			options: ["p1", "p2", "p3"]
		}
		tags: types.#MultiSelect & {
			options: ["bug", "feature", "docs"]
		}

		assignee: types.#Person
		due:      types.#Date

		estimate: types.#Number & {
			min: 0
			max: 21
		}
		budget: types.#Money & {
			currency: "GBP"
		}

		spec: types.#URL & {
			label: "Design doc"
		}
		notes: types.#LongText
	}
}

extensions: "kanban.tartan.rawkode.academy": kanban.#Extension & {
	#issues: extensions."issues.tartan.rawkode.academy"
	settings: boards: triage: {
		name:    "Triage"
		columns: props.status
		lanes:   props.priority
		group:   "project"
	}
}
${includeDelivery ? deliveryExtensions : ""}`;

export interface PushCommandsInput {
	/** The forge's origin, which `tt` signs in to. */
	forge: string;
	cloneUrl: string;
	repo: string;
	registry: string;
	/**
	 * The development Git host's token; empty pushes with the person's own sign-in, which the
	 * forge checks and records as the pusher.
	 */
	gitToken: string;
}

/** The shell steps from clone to push. */
export const pushCommands = ({ forge, cloneUrl, repo, registry, gitToken }: PushCommandsInput): string =>
	`${gitToken ? "" : `# once on this machine: lets Git use your sign-in\ntt login --forge ${forge}\n\n`}git clone ${cloneUrl}
cd ${repo}
mkdir -p cue.mod
# write cue.mod/module.cue and tartan.cue (above), then check them:
export CUE_REGISTRY=${registry}
cue export . -e extensions

git add cue.mod tartan.cue
git commit -m "Configure Tartan"
${
		gitToken
			? `git -c http.extraHeader="Authorization: Bearer ${gitToken}" push origin HEAD:main`
			: "git push origin HEAD:main"
	}
`;
