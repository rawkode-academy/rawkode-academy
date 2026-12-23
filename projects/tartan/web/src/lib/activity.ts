/**
 * A repository's activity: its event log, newest first (`GET <repo>/-/activity`), and how
 * each event reads in the feed.
 */

import type { IconName } from "../components/ui/Icon.vue";

/** One event of the log, as the feed serves it. */
export interface ActivityEvent {
	id: string;
	/** Its position in the repository's log, from 1. */
	seq: number;
	type: string;
	at_ms: number;
	data: Record<string, unknown>;
}

/** `GET <repo>/-/activity`: a page of events, newest first. */
export interface ActivityPage {
	events: ActivityEvent[];
	/** Whether older events remain: ask again with `before` the last event's `seq`. */
	more: boolean;
}

export type ActivityTone = "neutral" | "success" | "warning" | "danger";

/** How an event reads: an icon, a sentence, and what it links to. */
export interface ActivityLine {
	icon: IconName;
	tone: ActivityTone;
	/** The sentence, after the person who acted when there is one. */
	text: string;
	/** The person who acted: an account id or DID. */
	actor?: string;
	/** A branch or tag the event names, short. */
	ref?: string;
	/** Whether the branch or tag no longer exists, so it links nowhere. */
	gone?: boolean;
	/** A commit to link to. */
	sha?: string;
	/** A line of detail, such as why something was refused. */
	detail?: string;
}

const ZERO = /^0+$/;

/** `refs/heads/main` → `main`, `refs/tags/v1` → `v1`. */
export const shortRef = (name: string): string => name.replace(/^refs\/(heads|tags)\//, "");

const kindOf = (name: string, type: unknown): string =>
	type === "tag" || name.startsWith("refs/tags/") ? "tag" : "branch";

const str = (value: unknown): string => (typeof value === "string" ? value : "");
const num = (value: unknown): number => (typeof value === "number" ? value : 0);

/** Events the feed leaves out: `push.accepted` repeats the ref updates it carried. */
export const shown = (event: ActivityEvent): boolean => event.type !== "push.accepted";

/** How `event` reads in the feed. */
export const describe = (event: ActivityEvent): ActivityLine => {
	const d = event.data;
	const refName = str(d.ref_name);
	const ref = refName ? shortRef(refName) : undefined;
	switch (event.type) {
		case "ref.updated": {
			const kind = kindOf(refName, d.ref_type);
			const actor = str(d.pusher) || undefined;
			if (d.action === "delete" || ZERO.test(str(d.new))) {
				return { icon: "branch", tone: "neutral", text: `deleted ${kind}`, actor, ref, gone: true };
			}
			if (d.action === "create" || ZERO.test(str(d.old))) {
				return { icon: "branch", tone: "neutral", text: `created ${kind}`, actor, ref, sha: str(d.new) };
			}
			return { icon: "change", tone: "neutral", text: "pushed to", actor, ref, sha: str(d.new) };
		}
		case "ref.signatures.checked": {
			const count = num(d.objects_count);
			const commits = `${count} ${count === 1 ? "commit" : "commits"}`;
			if (d.compliant === false || d.problem) {
				return {
					icon: "signature",
					tone: "danger",
					text: "Signature check failed on",
					ref,
					sha: str(d.new) || undefined,
					detail: str(d.problem) || undefined,
				};
			}
			return { icon: "signature", tone: "success", text: `Signatures checked (${commits}) on`, ref, sha: str(d.new) || undefined };
		}
		case "ref.signature.violation": {
			const count = num(d.violations_count);
			return {
				icon: "alert",
				tone: "danger",
				text: `${count} ${count === 1 ? "commit breaks" : "commits break"} the signing policy on`,
				ref,
				sha: str(d.new) || undefined,
				detail: str(d.problem) || undefined,
			};
		}
		case "projects.indexed": {
			const count = num(d.count);
			const problems = num(d.problemCount);
			return {
				icon: "repo", tone: problems ? "warning" : "success",
				text: `Indexed ${count} cuenv ${count === 1 ? "project" : "projects"}`,
				detail: problems ? `${problems} ${problems === 1 ? "problem" : "problems"} during discovery or configuration` : undefined,
				sha: str(d.sha) || undefined,
			};
		}
		case "projects.changed":
		case "projects.refused": {
			const rejected = event.type === "projects.refused";
			const problems = Array.isArray(d.problems) ? d.problems.map(String) : [];
			return {
				icon: rejected ? "alert" : "repo", tone: rejected || problems.length ? "warning" : "neutral",
				text: rejected ? "Project discovery failed" : "Project map updated",
				detail: problems.join(" · ") || undefined, sha: str(d.sha) || undefined,
			};
		}
		case "config.applied": {
			const changes = Array.isArray(d.changes) ? d.changes.length : 0;
			return {
				icon: "settings",
				tone: "success",
				text: changes ? `Configuration applied: ${changes} ${changes === 1 ? "extension" : "extensions"} changed` : "Configuration applied",
				sha: str(d.sha) || undefined,
			};
		}
		case "config.refused": {
			const problems = Array.isArray(d.problems) ? d.problems.map(String) : [];
			return {
				icon: "alert",
				tone: "warning",
				text: "Configuration refused",
				sha: str(d.sha) || undefined,
				detail: problems.join("; ") || undefined,
			};
		}
		case "repo.moved":
			return {
				icon: "repo",
				tone: "neutral",
				text: `moved this repository from ${str(d.from)} to ${str(d.path)}`,
				actor: str(d.by) || undefined,
			};
		case "repo.ready":
			return { icon: "repo", tone: "neutral", text: "Repository created" };
		default: {
			const extension = /^extension\.(.+)$/.exec(event.type);
			if (extension) {
				return { icon: "puzzle", tone: "neutral", text: `Extension ${str(d.extension_id)} ${extension[1]}` };
			}
			return { icon: "history", tone: "neutral", text: event.type };
		}
	}
};
