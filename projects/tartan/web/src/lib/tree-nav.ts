/**
 * The sidebar tree's state: which groups are expanded (kept per browser in `localStorage`) and
 * the children of each group, listed lazily on first expansion and again when invalidated, as
 * after creating a child. The groups above the page being shown are always expanded.
 */

import { reactive } from "vue";
import { client } from "./client.ts";
import { ancestry } from "./paths.ts";
import type { TreeChild } from "./types.ts";

const KEY = "tartan.tree.expanded";

/** One group's listing: loading, listed, or failed. */
export interface Listing {
	children?: TreeChild[];
	error?: unknown;
	loading: boolean;
}

const stored = (): string[] => {
	try {
		const raw = globalThis.localStorage?.getItem(KEY);
		const parsed: unknown = raw ? JSON.parse(raw) : [];
		return Array.isArray(parsed) ? parsed.filter((p): p is string => typeof p === "string") : [];
	} catch {
		return [];
	}
};

const state = reactive({
	/** Group paths the person expanded; the top level ("") is always open. */
	expanded: new Set<string>(stored()),
	/** Listings by group path; "" is the top level. */
	listings: new Map<string, Listing>(),
});

const save = () => {
	try {
		globalThis.localStorage?.setItem(KEY, JSON.stringify([...state.expanded].sort()));
	} catch {
		// Private browsing: expansion then lasts for the page only.
	}
};

const load = async (path: string) => {
	const listing: Listing = state.listings.get(path) ?? { loading: true };
	listing.loading = true;
	state.listings.set(path, listing);
	try {
		const children = await client.children(path);
		state.listings.set(path, { children, loading: false });
	} catch (error) {
		state.listings.set(path, { error, loading: false });
	}
};

export const treeNav = {
	state,
	/** Whether `path` (a group) shows its children. */
	isExpanded: (path: string): boolean => path === "" || state.expanded.has(path),
	/** The listing of `path`, started on first use. */
	listing: (path: string): Listing => {
		if (!state.listings.has(path)) void load(path);
		return state.listings.get(path) ?? { loading: true };
	},
	toggle: (path: string): void => {
		if (state.expanded.has(path)) state.expanded.delete(path);
		else state.expanded.add(path);
		save();
	},
	/** Expands the groups above `path`, which the page at `path` is under. */
	reveal: (path: string): void => {
		const above = ancestry(path).slice(0, -1);
		let changed = false;
		for (const { path: group } of above) {
			if (!state.expanded.has(group)) {
				state.expanded.add(group);
				changed = true;
			}
		}
		if (changed) save();
	},
	/** Lists `path` again, as after creating a child of it. */
	invalidate: (path: string): void => {
		if (state.listings.has(path)) void load(path);
	},
	/** Forgets every listing, as when the sandbox is switched. */
	reset: (): void => state.listings.clear(),
};
