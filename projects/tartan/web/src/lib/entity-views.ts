/**
 * Which views a page offers for the entity it shows (slot `entity.view:<kind>`). A view that
 * names paths is for an entity that changes a file one of them matches; the web reads which
 * files those are from the change that the page's own document shows, whichever extension it is.
 */

import type { Contribution } from "./contributions.ts";
import { globMatches } from "./glob.ts";
import type { Range } from "./pulls.ts";
import type { UiDocument } from "./tartan-ui.ts";

/** The first range of commits that `doc` shows the diff of. */
export const changeShown = (doc: UiDocument | undefined): Range | null => {
	const find = (value: unknown): Range | null => {
		if (Array.isArray(value)) {
			for (const item of value) {
				const found = find(item);
				if (found) return found;
			}
			return null;
		}
		if (typeof value !== "object" || value === null) return null;
		const node = value as Record<string, unknown>;
		if (node.t === "diff" && typeof node.ref === "string" && typeof node.base === "string") {
			return { base_sha: node.base, head_sha: node.ref };
		}
		return find(Object.values(node));
	};
	return find(doc?.root);
};

/** The views for an entity that changes `paths`; `null` when that isn't known. */
export const viewsFor = (views: readonly Contribution[], paths: readonly string[] | null): Contribution[] =>
	views.filter((view) => !view.paths?.length || paths?.some((path) => view.paths!.some((glob) => globMatches(glob, path))));

/** A view's name in the page's address: its id, or with its extension when two views share it. */
export const viewKey = (views: readonly Contribution[], view: Contribution): string =>
	views.filter((other) => other.id === view.id).length > 1 || view.id === "page" ? `${view.extension}/${view.id}` : view.id;
