/**
 * The caller's notifications (`GET /-/api/notifications`): what the forge filed for them when
 * a signature check of their push failed, when a configuration commit they pushed was applied
 * or refused, and when an event names them. And how each one reads in the inbox.
 */

import { reactive } from "vue";
import { slugProblem } from "./slug.ts";
import { describe, shortRef, type ActivityLine, type ActivityTone } from "./activity.ts";
import type { IconName } from "../components/ui/Icon.vue";

/** Why a notification was filed. */
export type NotificationReason =
	| "signature_failed"
	| "signature_violation"
	| "config_applied"
	| "config_refused"
	| "named";

/** One notification, as the gateway serves it. */
export interface Notification {
	/** Its position in the inbox, increasing as notifications are filed. */
	n: number;
	type: string;
	reason: NotificationReason | string;
	at_ms: number;
	/** The actor whose log holds the event, such as `repo:<id>`. */
	source: string;
	/** The event's position in that log. */
	seq: number;
	/** The repository's path, such as `acme/api`, when the forge knows it. */
	repo_path: string | null;
	read: boolean;
	data: Record<string, unknown>;
}

/** `GET /-/api/notifications`: a page, newest first, and the unread count. */
export interface NotificationPage {
	notifications: Notification[];
	/** Whether older notifications remain: ask again with `before` the last one's `n`. */
	more: boolean;
	/** Every unread notification, whatever the page holds. */
	unread: number;
}

/** `POST /-/api/notifications/read`: how many changed, and how many stay unread. */
export interface MarkReadResult {
	marked: number;
	unread: number;
}

/** How a notification reads: the event's line, with a sentence addressed to the recipient. */
export interface NotificationLine {
	icon: IconName;
	tone: ActivityTone;
	text: string;
	/** The person who acted, for a notification that names its recipient. */
	actor?: string;
	ref?: string;
	sha?: string;
	detail?: string;
}

const str = (value: unknown): string => (typeof value === "string" ? value : "");

/** How `notification` reads in the inbox. */
export const explain = (notification: Notification): NotificationLine => {
	const line: ActivityLine = describe({
		id: `${notification.source}:${notification.seq}`,
		seq: notification.seq,
		type: notification.type,
		at_ms: notification.at_ms,
		data: notification.data,
	});
	const d = notification.data;
	const ref = str(d.ref_name) ? shortRef(str(d.ref_name)) : undefined;
	const base = { sha: line.sha, detail: line.detail, ref };
	switch (notification.reason) {
		case "signature_failed":
			return { ...base, icon: "signature", tone: "danger", text: "Your push failed the signature check on" };
		case "signature_violation":
			return { ...base, icon: "alert", tone: "danger", text: "Commits you pushed break the signing policy on" };
		case "config_applied":
			return { ...base, ref: undefined, icon: "settings", tone: "success", text: `${line.text}, from your push` };
		case "config_refused":
			return { ...base, ref: undefined, icon: "alert", tone: "warning", text: "The configuration you pushed was refused" };
		default: {
			const said = str(d.summary) || str(d.title);
			return {
				...base,
				icon: "inbox",
				tone: "neutral",
				text: said || line.text,
				actor: str(d.actor) || undefined,
			};
		}
	}
};

/**
 * Where the web shows a notification's repository: its parent group path (empty for a
 * top-level repository) and its slug, which `repoParams` turns into route params.
 */
export const repoOf = (notification: Notification): { org: string; repo: string } | undefined => {
	const parts = notification.repo_path?.split("/").filter(Boolean) ?? [];
	return parts.length > 0 ? { org: parts.slice(0, -1).join("/"), repo: parts.at(-1)! } : undefined;
};

/** Restrict first-party review links to local, well-formed forge paths. An
 * extension event must never provide a free-form URL for an inbox item. */
export const reviewTarget = (item: Notification): string | undefined => {
	if (item.reason !== "named" && item.reason !== "holder") return;
	if (!/^x\.reviews\.tartan\.rawkode\.academy\.review\.(created|updated|wanted)$/.test(item.type)) return;
	if (item.data.extension !== "reviews.tartan.rawkode.academy") return;
	const path = item.repo_path;
	if (!path || path.split("/").some(slugProblem)) return;
	const id = str(item.data.id);
	// A review of a pull request is on the pull request's page.
	if (/^[1-9][0-9]{0,8}$/.test(id) && item.data.project == null) return `/${path}/-/x/pulls.tartan.rawkode.academy/${id}`;
	if (!/^[0-7][0-9a-hjkmnp-tv-z]{25}$/i.test(id)) return;
	const project = item.data.project;
	if (project != null && (typeof project !== "string" || !/^[a-z0-9][a-z0-9._-]{0,99}$/.test(project))) return;
	const scope = project ? `/p/${project}` : "";
	return `/${path}/-${scope}/x/reviews.tartan.rawkode.academy/${id}`;
};

/** The unread count the header shows, kept fresh by the inbox and a slow poll. */
export const inbox = reactive({ unread: 0 });
