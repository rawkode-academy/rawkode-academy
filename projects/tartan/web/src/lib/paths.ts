/**
 * Where things are in the web: every group and repository at its path in the tree
 * (`/acme/platform/api`), and a repository's pages after `/-/` (`/acme/platform/api/-/tree`).
 * Slugs never start with `-`, so `/-/` can only end a node's path.
 *
 * The router's repository routes take `org`, the repository's parent group path as segments
 * (none for a top-level repository), and `repo`, its slug. The views keep `org` as one string
 * (`acme/platform`), which [`repoParams`] splits.
 */

import type { RouteLocationRaw, RouteParamsGeneric } from "vue-router";

const segments = (path: string) => path.split("/").filter(Boolean);

/**
 * The clean URL for a link from the hash router (`#/acme/api/-/issues?x=1` is
 * `/acme/api/-/issues?x=1`), or null when `hash` is not one (an in-page anchor such as `#usage`).
 */
export const legacyHashPath = (hash: string): string | null => (hash.startsWith("#/") ? hash.slice(1) : null);

/** `org` and `repo` joined into the repository's path. */
export const joinPath = (org: string, repo: string): string => [...segments(org), ...segments(repo)].join("/");

/** The params of a repository route, from the parent group path and the slug. */
export const repoParams = (org: string, repo: string): { org: string[]; repo: string } => ({
	org: segments(org),
	repo,
});

/** A repository route's parent group path, as one string (empty at the top level). */
export const orgParam = (params: RouteParamsGeneric): string => {
	const org = params.org;
	return Array.isArray(org) ? org.join("/") : typeof org === "string" ? org : "";
};

/** Splits a node path into its parent group path and its slug. */
export const splitPath = (path: string): { org: string; repo: string } => {
	const parts = segments(path);
	return { org: parts.slice(0, -1).join("/"), repo: parts.at(-1) ?? "" };
};

/** A group or repository, at its path; the empty path is the top level. */
export const nodeLocation = (path: string): RouteLocationRaw => {
	const parts = segments(path);
	return parts.length === 0 ? { name: "orgs" } : { name: "node", params: { path: parts } };
};

/**
 * Where a project's pages are, after a repository's `/-/` (`/acme/mono/-/p/web`). An extension
 * scope is a repository's slug alone (its own installations) or, for a project's, the slug and
 * the project joined by this mark (`mono/-/p/web`): slugs hold no `/`, so it reads back
 * unambiguously, and the views pass a scope wherever they would pass a slug to reach
 * installations.
 */
export const PROJECT_MARK = "/-/p/";

/** The extension scope of `repo`'s project `project`, or of the repository itself. */
export const scopeOf = (repo: string, project?: string | null): string =>
	project ? `${repo}${PROJECT_MARK}${project}` : repo;

/** A scope's repository slug and project (null for the repository's own installations). */
export const unscope = (scope: string): { repo: string; project: string | null } => {
	const at = scope.indexOf(PROJECT_MARK);
	return at < 0 ? { repo: scope, project: null } : { repo: scope.slice(0, at), project: scope.slice(at + PROJECT_MARK.length) };
};

/** A project's overview. */
export const projectLocation = (org: string, repo: string, project: string): RouteLocationRaw => ({
	name: "project",
	params: { ...repoParams(org, repo), project },
});

/** A repository's overview or, for a project's scope, the project's. */
export const repoLocation = (org: string, repo: string): RouteLocationRaw => {
	const scoped = unscope(repo);
	return scoped.project
		? projectLocation(org, scoped.repo, scoped.project)
		: nodeLocation(joinPath(org, repo));
};

/** The ancestors of a path, outermost first, each with its slug and path. */
export const ancestry = (path: string): { slug: string; path: string }[] => {
	const parts = segments(path);
	return parts.map((slug, i) => ({ slug, path: parts.slice(0, i + 1).join("/") }));
};

/**
 * The paths the jump field offers for `query`, best first: the path itself, paths starting with
 * it, then paths it abbreviates, where each of its segments starts the path's segment at the
 * same place (`o/d/e` abbreviates `oss/devtools/editors`).
 */
export const jumpMatches = (query: string, paths: readonly string[], limit = 8): string[] => {
	const wanted = segments(query.toLowerCase()).join("/");
	if (!wanted) return [];
	const parts = wanted.split("/");
	const abbreviates = (path: string) => {
		const own = path.split("/");
		return own.length === parts.length && parts.every((part, i) => own[i]!.startsWith(part));
	};
	const exact = paths.filter((path) => path === wanted);
	const started = paths.filter((path) => path !== wanted && path.startsWith(wanted));
	const abbreviated = paths.filter((path) => !path.startsWith(wanted) && abbreviates(path));
	return [...exact, ...started, ...abbreviated].slice(0, limit);
};
