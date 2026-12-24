/**
 * The UI a repository's extensions contribute (spec: extension-contributions), as
 * `GET /-/api/tree/{repo path}/-/contributions` lists it, and the per-repository registry
 * every view reads it from. The web knows slots, never extensions: what it shows is this data.
 *
 * Pages live under one generic mount, `/:org/:repo/-/x/:extension/<page route>`. A `repo.tab`
 * also gets a short alias at the repository's root from its title (`Issues` → `/:org/:repo/issues`),
 * unless a route of the web or an earlier tab already has that name; links resolve to the alias
 * when there is one.
 */

import { reactive } from "vue";
import type { Right } from "./types.ts";
import { unscope } from "./paths.ts";

/** The slot catalogue the web understands. */
export const CATALOGUE = "tartan-slots@1";

/** A page or slot entry, as the contributions endpoint lists it. */
export interface Contribution {
	extension: string;
	extensionName: string;
	id: string;
	/** The catalogue slot, such as `repo.tab` or `entity.panel:issue`. */
	slot: string;
	/** `page` opens [`page`]; `render` renders in place. */
	kind: "page" | "render";
	title: string | null;
	icon: string | null;
	right: Right;
	/** The globs an entity's changed files are matched with; absent when a view is for every entity. */
	paths?: string[];
	/** What to post to `…/extensions/{extension}/render/{render}`. */
	render: string;
	page: { id: string; route: string; title: string } | null;
	/** The declared badge's value; absent when none is declared. */
	badge?: number | string | null;
}

export interface ActionInfo {
	extension: string;
	id: string;
	right: Right;
	invalidates: string[];
	events: string[];
	input: unknown;
}

export interface CommandInfo {
	extension: string;
	id: string;
	title: string;
	action: string;
	icon: string | null;
	right: Right;
}

export interface Contributions {
	catalogue: string;
	rights: Right[];
	contributions: Contribution[];
	actions: ActionInfo[];
	commands: CommandInfo[];
}

/** Where a render or action comes from: what the slot shows. */
export interface ViewContext {
	/** The path below the extension's base page, matched against the page's route. */
	route?: string;
	ref?: string;
	path?: string;
	entity?: { kind: string; id: string };
}

/** The body of `…/render/{render}`. */
export interface RenderBody extends ViewContext {
	props?: Record<string, unknown>;
}

/** The body of `…/actions/{action}`. */
export interface ActionBody extends ViewContext {
	payload?: Record<string, unknown>;
	contribution?: string;
}

// ---------------------------------------------------------------------------------------------
// Slots

/** The entries of one slot, in installation order. */
export const inSlot = (all: Contributions | undefined, slot: string): Contribution[] =>
	all?.contributions.filter((c) => c.slot === slot) ?? [];

/** The repository's tabs. */
export const tabs = (all: Contributions | undefined): Contribution[] => inSlot(all, "repo.tab");

/** The panels shown beside an entity of `kind`. */
export const entityPanels = (all: Contributions | undefined, kind: string): Contribution[] =>
	inSlot(all, `entity.panel:${kind}`);

/** The views of an entity of `kind`, beside its page's own content. */
export const entityViews = (all: Contributions | undefined, kind: string): Contribution[] =>
	inSlot(all, `entity.view:${kind}`);

/** The commands, with their extension's name. */
export const commands = (all: Contributions | undefined): (CommandInfo & { extensionName: string })[] =>
	(all?.commands ?? []).map((command) => ({
		...command,
		extensionName: all?.contributions.find((c) => c.extension === command.extension)?.extensionName ??
			command.extension,
	}));

/** Whether the caller may run an action of an extension. */
export const mayRun = (all: Contributions | undefined, extension: string, action: string): boolean =>
	all?.actions.some((a) => a.extension === extension && a.id === action) ?? false;

/** The extensions that contribute anything, in installation order. */
export const extensionsOf = (all: Contributions | undefined): { id: string; name: string }[] => {
	const seen = new Map<string, string>();
	for (const c of all?.contributions ?? []) if (!seen.has(c.extension)) seen.set(c.extension, c.extensionName);
	return [...seen].map(([id, name]) => ({ id, name }));
};

// ---------------------------------------------------------------------------------------------
// Routes

/**
 * The parameters `path` gives `pattern` (`boards/:board?`, `:number`, ``), or null when it
 * does not match; as the forge matches page routes.
 */
export const matchRoute = (pattern: string, path: string): Record<string, string> | null => {
	const parts = pattern.split("/").filter(Boolean);
	const segments = path.split("/").filter(Boolean);
	const params: Record<string, string> = {};
	let index = 0;
	for (const part of parts) {
		const value = segments[index];
		if (part.startsWith(":")) {
			const optional = part.endsWith("?");
			const name = part.slice(1, optional ? -1 : undefined);
			if (value === undefined) {
				if (optional) {
					index += 1;
					continue;
				}
				return null;
			}
			if (value.length === 0 || value.length > 256) return null;
			params[name] = value;
		} else if (part !== value) {
			return null;
		}
		index += 1;
	}
	return segments.length <= index ? params : null;
};

/** The page contributions of an extension: each opens a page, by its slot entry. */
export const pagesOf = (all: Contributions | undefined, extension: string): Contribution[] => {
	const seen = new Set<string>();
	return (all?.contributions ?? []).filter((c) => {
		if (c.extension !== extension || !c.page || seen.has(c.page.id)) return false;
		seen.add(c.page.id);
		return true;
	});
};

/** The page of `extension` that answers `rest` (the path below its base page), with its parameters. */
export const matchPage = (
	all: Contributions | undefined,
	extension: string,
	rest: string,
): { contribution: Contribution; params: Record<string, string> } | null => {
	const path = rest.replace(/^\/+|\/+$/g, "");
	// Literal routes first, so `new` would win over `:number`.
	const pages = pagesOf(all, extension).sort((a, b) => specificity(b) - specificity(a));
	for (const contribution of pages) {
		const params = matchRoute(contribution.page!.route, path);
		if (params) return { contribution, params };
	}
	return null;
};

const specificity = (c: Contribution): number =>
	(c.page?.route ?? "").split("/").filter((p) => p && !p.startsWith(":")).length;

/**
 * The entity a page shows, by convention: a page whose id names an entity kind that panels
 * or views are contributed for, and whose route has exactly one parameter, shows the entity of that
 * kind whose id is the parameter (Issues' `issue` page at `:number` shows issue 7).
 */
export const pageEntity = (
	all: Contributions | undefined,
	page: Contribution,
	params: Record<string, string>,
): { kind: string; id: string } | null => {
	const kind = page.page?.id;
	const values = Object.values(params);
	if (!kind || values.length !== 1) return null;
	if (entityPanels(all, kind).length === 0 && entityViews(all, kind).length === 0) return null;
	return { kind, id: values[0]! };
};

/**
 * Where the entity `kind`/`id` is shown, by the same convention as [`pageEntity`]: the page,
 * of whichever extension, whose id is the kind and whose route is one parameter (Issues'
 * `issue` page at `:number` shows issue 7). Null when no installed extension shows that kind.
 */
export const entityPath = (
	all: Contributions | undefined,
	org: string,
	repo: string,
	kind: string,
	id: string,
): string | null => {
	const page = (all?.contributions ?? []).find((c) => {
		const route = c.page?.route.split("/").filter(Boolean) ?? [];
		return c.page?.id === kind && route.length === 1 && route[0]!.startsWith(":") && !route[0]!.endsWith("?");
	});
	if (!page) return null;
	return `${basePath(all, org, repo, page.extension)}/${encodeURIComponent(id)}`;
};

/** Names the web's own repository routes use, which an alias may not take. */
export const RESERVED_ALIASES = new Set(["-", "commit", "commits", "tree", "blob", "settings", "p"]);

const slugOf = (text: string): string =>
	text.toLowerCase().normalize("NFKD").replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

/** The short alias of each extension with a tab, by extension id. */
export const aliases = (all: Contributions | undefined): Map<string, string> => {
	const byExtension = new Map<string, string>();
	const taken = new Set(RESERVED_ALIASES);
	for (const tab of tabs(all)) {
		if (byExtension.has(tab.extension)) continue;
		const alias = slugOf(tab.title ?? tab.page?.title ?? "");
		if (!alias || taken.has(alias)) continue;
		taken.add(alias);
		byExtension.set(tab.extension, alias);
	}
	return byExtension;
};

/** The extension an alias names, if any. */
export const resolveAlias = (all: Contributions | undefined, alias: string): string | null => {
	for (const [extension, name] of aliases(all)) if (name === alias) return extension;
	return null;
};

/** An extension's base page: the path its relative links resolve against. */
export const basePath = (
	all: Contributions | undefined,
	org: string,
	repo: string,
	extension: string,
): string => {
	const { repo: slug, project } = unscope(repo);
	const node = `/${[...org.split("/").filter(Boolean), slug].map(encodeURIComponent).join("/")}/-`;
	const root = project ? `${node}/p/${encodeURIComponent(project)}` : node;
	const alias = aliases(all).get(extension);
	return alias ? `${root}/${alias}` : `${root}/x/${encodeURIComponent(extension)}`;
};

/** The path a page contribution opens at, when its route needs no parameter. */
export const pagePath = (base: string, contribution: Contribution): string => {
	const fixed = (contribution.page?.route ?? "")
		.split("/")
		.filter(Boolean)
		.filter((part) => !part.endsWith("?"));
	return fixed.some((part) => part.startsWith(":")) ? base : [base, ...fixed].join("/");
};

/** A link a document names, resolved: inside the web (a router path) or outside it. */
export type ResolvedLink = { to: string } | { href: string };

const HREF = /^(https?:\/\/[^\s]+|\/([^/\s\\][^\s\\]*)?|[A-Za-z0-9._~-]+([/?#][^\s\\]*)?)$/;

/**
 * Resolves a document's `href`: http(s) URLs go out, forge paths and paths relative to the
 * extension's base page stay in the web. Anything else (another scheme, `//host`) is refused.
 */
export const resolveHref = (href: string, base: string): ResolvedLink | null => {
	if (href.length > 2048 || !HREF.test(href)) return null;
	if (/^https?:\/\//.test(href)) return { href };
	if (href.startsWith("/")) return { to: href };
	// Resolved as a browser would, against the base page as a directory, so `../x` works;
	// any result is a forge path, which absolute links may name anyway.
	const url = new URL(href, `http://forge.invalid${base.replace(/\/+$/, "")}/`);
	return { to: `${url.pathname}${url.search}${url.hash}` };
};

// ---------------------------------------------------------------------------------------------
// The registry

interface Entry {
	data: Contributions | undefined;
	error: unknown;
	loading: Promise<void> | undefined;
	at: number;
}

const entries = reactive(new Map<string, Entry>());

const keyOf = (org: string, repo: string, scope: string) => `${scope}\u0000${org}/${repo}`;

/** How long a loaded listing is used before a visit loads it again in the background. */
export const STALE_MS = 30_000;

/**
 * The contributions of repositories, loaded once per repository and kept until they go
 * stale, an action changes them (badges), or the person refreshes the installed extensions.
 * `scope` separates gateways (the sandbox and the real one).
 */
export const createRegistry = (
	load: (org: string, repo: string, signal?: AbortSignal) => Promise<Contributions>,
	scope: () => string = () => "",
) => {
	const entry = (org: string, repo: string): Entry => {
		const key = keyOf(org, repo, scope());
		let found = entries.get(key);
		if (!found) {
			found = { data: undefined, error: undefined, loading: undefined, at: 0 };
			entries.set(key, found);
			found = entries.get(key)!;
		}
		return found;
	};

	/** Loads a repository's contributions, unless fresh ones are kept; `force` loads again. */
	const ensure = (org: string, repo: string, force = false): Promise<void> => {
		const current = entry(org, repo);
		if (current.loading) return current.loading;
		if (!force && current.data && Date.now() - current.at < STALE_MS) return Promise.resolve();
		current.loading = load(org, repo).then(
			(data) => {
				current.data = data;
				current.error = undefined;
				current.at = Date.now();
			},
			(error: unknown) => {
				// A failed refresh keeps the last listing.
				if (!current.data) current.error = error;
			},
		).finally(() => (current.loading = undefined));
		return current.loading;
	};

	return {
		ensure,
		/** The listing, once loaded (reactive). */
		get: (org: string, repo: string): Contributions | undefined => entry(org, repo).data,
		error: (org: string, repo: string): unknown => entry(org, repo).error,
		loading: (org: string, repo: string): boolean => !!entry(org, repo).loading,
		/** Loads again in the background, as after an action or an install change. */
		refresh: (org: string, repo: string) => ensure(org, repo, true),
		/** Forgets every listing. */
		clear: () => entries.clear(),
	};
};

export type Registry = ReturnType<typeof createRegistry>;
