/**
 * Routes, as clean URLs in history mode. Every group and repository is at its path in the
 * tree (`/acme/platform/api`), and a repository's pages follow `/-/` (`/acme/platform/api/-/tree`).
 * Whatever serves the web answers every app route with `index.html` (see `lib/app-routes.ts`),
 * and links from the hash router's days (`/#/acme/api`) are rewritten before the first route.
 * Slugs never start with `-`, so the forge's own pages (`/-/settings`, `/-/inbox`, `/-/import`,
 * `/-/sign-in`, `/-/cli-login`) cannot collide with a node, and `/-/` always ends a node's path.
 *
 * Every page but sign-in needs to know who the caller is: the guard reads `GET /-/api/me`
 * once. Only account and administration pages require sign-in.
 */

import { createRouter, createWebHistory, type Router, type RouteRecordRaw } from "vue-router";
import { account, signedIn } from "./lib/account.ts";
import { loadAccount } from "./lib/client.ts";
import { cancelPageReads, preparePage } from "./lib/page-reads.ts";
import { joinPath, legacyHashPath, orgParam } from "./lib/paths.ts";
import { returnToFor } from "./lib/signin.ts";

const ExtensionPage = () => import("./views/ExtensionPage.vue");
const CodeView = () => import("./views/CodeView.vue");

/** A path segment that is a slug: anything but one starting with `-`. */
const SLUG = "[^/-][^/]*";

/**
 * A node (`/:path+`) is a group or a repository, which `NodeView` learns from the tree API: a
 * group's page lists its children, a repository's is its overview. Repository pages beyond the
 * overview are under `/-/`, where `org` is the parent group path (zero or more segments) and
 * `repo` the slug. Extensions add the rest: one generic mount takes every page an extension
 * contributes (`/-/x/<extension>/<route>`), and each tab is also reachable under an alias from
 * its title (`/-/issues/7`), resolved from the repository's contributions rather than from any
 * extension the web knows. A monorepo's cuenv projects have the same pages below
 * `/-/p/<project>/`, reaching the project's own installations.
 */
export const routes: RouteRecordRaw[] = [
	{ path: "/", name: "orgs", component: () => import("./views/OrgsView.vue") },
	{ path: "/-/settings", name: "settings", meta: { requiresAuth: true }, component: () => import("./views/SettingsView.vue") },
	{ path: "/-/inbox", name: "inbox", meta: { requiresAuth: true }, component: () => import("./views/InboxView.vue") },
	{ path: "/-/import", name: "import", meta: { requiresAuth: true }, component: () => import("./views/ImportView.vue") },
	{
		path: "/-/sign-in",
		name: "sign-in",
		component: () => import("./views/SignInView.vue"),
		meta: { public: true },
	},
	{
		path: "/-/design",
		name: "design",
		component: () => import("./views/DesignView.vue"),
		meta: { public: true },
	},
	{ path: "/-/cli-login", name: "cli-login", meta: { requiresAuth: true }, component: () => import("./views/CliLoginView.vue") },
	{ path: "/-/allow-main", name: "allow-main", meta: { requiresAuth: true }, component: () => import("./views/AllowMainView.vue") },
	// Settings of a group or a repository, which `NodeView` tells apart.
	{
		path: `/:org(${SLUG})*/:repo(${SLUG})/-/settings`,
		name: "repo-settings",
		component: () => import("./views/NodeView.vue"),
		props: (route) => ({ path: joinPath(orgParam(route.params), String(route.params.repo)), settings: true }),
	},
	{
		path: `/:org(${SLUG})*/:repo(${SLUG})/-`,
		component: () => import("./views/RepoLayout.vue"),
		props: (route) => ({ org: orgParam(route.params), repo: route.params.repo }),
		children: [
			{
				path: "commit/:sha([0-9a-f]{40,64})/signature",
				name: "commit-signature",
				component: () => import("./views/CommitSignatureView.vue"),
			},
			// The code spine: files at a ref, the history, and one change with its diff.
			{ path: "tree/:rest(.*)*", name: "code-tree", component: CodeView },
			{ path: "blob/:rest(.*)*", name: "code-blob", component: CodeView },
			{ path: "search", name: "code-search", component: () => import("./views/SearchView.vue") },
			{ path: "activity", name: "activity", component: () => import("./views/ActivityView.vue") },
			{ path: "changes", name: "changes", component: () => import("./views/ChangesView.vue") },
			// Pull requests had these addresses before they were an extension.
			{
				path: "pulls/:number(\\d+)?",
				redirect: ({ params }) => ({
					name: "extension",
					params: {
						org: params.org,
						repo: params.repo,
						ext: "pulls.tartan.rawkode.academy",
						rest: params.number ? [params.number as string] : [],
					},
				}),
			},
			{
				path: "change/:sha([0-9a-f]{7,64})",
				name: "change",
				component: () => import("./views/ChangeView.vue"),
				props: true,
			},
			// A cuenv project of a monorepo: its overview, and its installations' pages as a
			// repository's are (spec monorepo-projects).
			{ path: "p/:project", name: "project", component: () => import("./views/ProjectOverview.vue") },
			{ path: "p/:project/x/:ext/:rest(.*)*", name: "project-extension", component: ExtensionPage },
			{ path: "p/:project/:alias/:rest(.*)*", name: "project-extension-alias", component: ExtensionPage },
			// Every extension page, generically: the extension's id, then its page's route.
			{ path: "x/:ext/:rest(.*)*", name: "extension", component: ExtensionPage },
			// A tab's alias (`issues`, `boards`): the extension whose tab has that title.
			{ path: ":alias/:rest(.*)*", name: "extension-alias", component: ExtensionPage },
		],
	},
	// A group or a repository's overview, by its path.
	{
		path: `/:path(${SLUG})+`,
		name: "node",
		component: () => import("./views/NodeView.vue"),
		props: (route) => ({ path: ([] as string[]).concat(route.params.path ?? []).join("/") }),
	},
	{ path: "/:rest(.*)*", name: "not-found", component: () => import("./views/NotFoundView.vue") },
];

/** Pages a person the forge does not admit may still use: sign-in and approving `tt`. */
export const OPEN_TO_EVERYONE_SIGNED_IN = ["sign-in", "cli-login", "design"];

/** Preserve the destination when a page requires sign-in. */
export const guard = (router: Router): void => {
	// Overlap route downloads with reads only after checking access. A later
	// navigation supersedes any guard still waiting for the session.
	let navigation = 0;
	router.beforeEach((to, from) => {
		if (to.path === from.path && from.name) return;
		const current = ++navigation;
		cancelPageReads();
		if (!to.meta.public) void loadAccount().then(() => {
			if (current !== navigation || (to.meta.requiresAuth && !signedIn.value?.rights.length)) return;
			preparePage(to);
		});
	});
	router.beforeResolve(async (to) => {
		if (to.meta.public) return true;
		if (account.status === "loading") await loadAccount();
		if (to.meta.requiresAuth && account.status === "ready" && account.me?.anonymous) {
			return { name: "sign-in", query: { return_to: returnToFor(to.fullPath) } };
		}
		return true;
	});
};

// A link from the hash router (`/#/acme/api/-/issues`) becomes its clean URL, in place.
if (typeof window !== "undefined") {
	const legacy = legacyHashPath(window.location.hash);
	if (legacy) window.history.replaceState(window.history.state, "", legacy);
}

export const router = createRouter({
	history: createWebHistory(),
	routes,
	// A spot on the page already open is scrolled to by whatever shows it.
	scrollBehavior: (to, from, saved) => saved ?? (to.hash && to.path === from.path ? false : { top: 0 }),
});

guard(router);
