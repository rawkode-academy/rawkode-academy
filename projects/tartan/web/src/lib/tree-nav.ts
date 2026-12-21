/**
 * The sidebar tree's state: which nodes are expanded (kept per browser in `localStorage`) and
 * the children of each group, listed lazily on first expansion and again when invalidated, as
 * after creating a child. The groups above the page being shown are always expanded.
 *
 * A repository expands too: into its cuenv projects (by cuenv group) when it has two or more,
 * each project into the tabs its installations contribute, or else into its own tabs. Those
 * rows are keyed below the repository's path after `/-/` (`mono/-/g/<group>`,
 * `mono/-/p/<project>`), which no node path can be.
 */

import { reactive, watch } from "vue";
import { account } from "./account.ts";
import { settings } from "./settings.ts";
import { client } from "./client.ts";
import { isNotFound } from "./api.ts";
import { ancestry } from "./paths.ts";
import type { ProjectInfo, TreeChild } from "./types.ts";

const KEY = "tartan.tree.expanded";

/** One group's listing: loading, listed, or failed. */
export interface Listing {
	children?: TreeChild[];
	error?: unknown;
	loading: boolean;
	loadedAt?: number;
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

/** One repository's cuenv projects: loading, listed, or failed. */
export interface ProjectListing {
	projects?: ProjectInfo[];
	error?: unknown;
	loading: boolean;
}

const state = reactive({
	/** Group paths the person expanded; the top level ("") is always open. */
	expanded: new Set<string>(stored()),
	/** Listings by group path; "" is the top level. */
	listings: new Map<string, Listing>(),
	/** Project listings by repository path. */
	projects: new Map<string, ProjectListing>(),
});

/** The key of a cuenv group's row under a repository. */
export const groupKey = (repoPath: string, group: string): string => `${repoPath}/-/g/${group}`;
/** The key of a project's row under a repository. */
export const projectKey = (repoPath: string, project: string): string => `${repoPath}/-/p/${project}`;
/** A repository path's parent group path and slug, as the client takes them. */
export const splitRepo = (repoPath: string): { org: string; repo: string } => {
	const parts = repoPath.split("/").filter(Boolean);
	return { org: parts.slice(0, -1).join("/"), repo: parts[parts.length - 1] ?? "" };
};

const save = () => {
	try {
		globalThis.localStorage?.setItem(KEY, JSON.stringify([...state.expanded].sort()));
	} catch {
		// Private browsing: expansion then lasts for the page only.
	}
};

const load = async (path: string) => {
	// A refresh can supersede an earlier read, including across a sign-out.
	state.listings.set(path, { children: state.listings.get(path)?.children, loading: true });
	const listing = state.listings.get(path);
	try {
		const children = await client.children(path);
		if (state.listings.get(path) === listing) {
			state.listings.set(path, { children, loading: false, loadedAt: Date.now() });
		}
	} catch (error) {
		if (state.listings.get(path) === listing) state.listings.set(path, { error, loading: false });
	}
};

const loadProjects = async (repoPath: string) => {
	const listing: ProjectListing = { projects: state.projects.get(repoPath)?.projects, loading: true };
	state.projects.set(repoPath, listing);
	const current = state.projects.get(repoPath);
	const { org, repo } = splitRepo(repoPath);
	let next: ProjectListing;
	try {
		next = { projects: await client.listProjects(org, repo), loading: false };
	} catch (error) {
		// Older gateways have no project endpoint: such a repository has none.
		next = isNotFound(error) ? { projects: [], loading: false } : { error, loading: false };
	}
	if (state.projects.get(repoPath) === current) state.projects.set(repoPath, next);
};

watch(
	[() => account.me, () => settings.sandbox],
	() => {
		state.listings.clear();
		state.projects.clear();
	},
	{ flush: "sync" },
);

export const treeNav = {
	state,
	/** Whether `path` (a group) shows its children. */
	isExpanded: (path: string): boolean => path === "" || state.expanded.has(path),
	/** The listing of `path`, started on first use. */
	listing: (path: string): Listing => {
		if (!state.listings.has(path)) void load(path);
		return state.listings.get(path) ?? { loading: true };
	},
	/** A repository's cuenv projects, listed on first use. */
	projects: (repoPath: string): ProjectListing => {
		if (!state.projects.has(repoPath)) void loadProjects(repoPath);
		return state.projects.get(repoPath) ?? { loading: true };
	},
	/** A repository's projects, if already listed, without listing them. */
	knownProjects: (repoPath: string): ProjectInfo[] | undefined => state.projects.get(repoPath)?.projects,
	/** Keeps a repository's projects that a page has just listed. */
	rememberProjects: (repoPath: string, projects: ProjectInfo[]): void => {
		state.projects.set(repoPath, { projects, loading: false });
	},
	remember: (path: string, children: TreeChild[]): void => {
		state.listings.set(path, { children, loading: false, loadedAt: Date.now() });
	},
	/** Reuse a fresh sidebar listing when visiting the home page, refresh older ones in place. */
	visitRoot: (): void => {
		const top = state.listings.get("");
		if (!top?.loading && (!top?.loadedAt || Date.now() - top.loadedAt >= 10_000)) void load("");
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
		for (const [index, { path: group }] of above.entries()) {
			// Fetch the first few ancestors together. Very deep or invalid URLs
			// leave the rest to lazy expansion instead of flooding the gateway.
			if (index < 4 && !state.listings.has(group)) void load(group);
			if (!state.expanded.has(group)) {
				state.expanded.add(group);
				changed = true;
			}
		}
		if (changed) save();
	},
	/** Expands rows (a repository, a cuenv group, a project) the page is in. */
	open: (...keys: string[]): void => {
		let changed = false;
		for (const key of keys) {
			if (!state.expanded.has(key)) {
				state.expanded.add(key);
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
	reset: (): void => {
		state.listings.clear();
		state.projects.clear();
	},
};
