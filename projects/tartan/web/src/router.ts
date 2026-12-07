/**
 * Routes, in the URL hash so the static build works from any file server and deep links
 * survive reloads without server rewrites. Org and repository slugs never start with `-`,
 * so the forge's own pages (`/-/settings`, `/-/inbox`, `/-/sign-in`, `/-/cli-login`) cannot collide with
 * an org.
 *
 * Every page but sign-in needs to know who the caller is: the guard reads `GET /-/api/me`
 * once and sends an anonymous visitor to sign in, with `return_to` naming the page they asked
 * for. There is no public view: anonymous callers get 401 on all of `/-/api`.
 */

import { createRouter, createWebHashHistory, type Router, type RouteRecordRaw } from "vue-router";
import { account } from "./lib/account.ts";
import { loadAccount } from "./lib/client.ts";
import { returnToFor } from "./lib/signin.ts";

const ExtensionPage = () => import("./views/ExtensionPage.vue");
const CodeView = () => import("./views/CodeView.vue");

/**
 * Repository pages beyond the overview come from extensions: one generic mount takes every
 * page an extension contributes (`/:org/:repo/-/x/<extension>/<route>`), and each tab is also
 * reachable under an alias from its title (`/:org/:repo/issues/7`), resolved from the
 * repository's contributions rather than from any extension the web knows.
 */
export const routes: RouteRecordRaw[] = [
	{ path: "/", name: "orgs", component: () => import("./views/OrgsView.vue") },
	{ path: "/-/settings", name: "settings", component: () => import("./views/SettingsView.vue") },
	{ path: "/-/inbox", name: "inbox", component: () => import("./views/InboxView.vue") },
	{
		path: "/-/sign-in",
		name: "sign-in",
		component: () => import("./views/SignInView.vue"),
		meta: { public: true },
	},
	{ path: "/-/cli-login", name: "cli-login", component: () => import("./views/CliLoginView.vue") },
	{ path: "/:org", name: "org", component: () => import("./views/OrgView.vue"), props: true },
	{
		path: "/:org/:repo",
		component: () => import("./views/RepoLayout.vue"),
		props: (route) => ({ org: route.params.org, repo: route.params.repo }),
		children: [
			{ path: "", name: "repo", component: () => import("./views/RepoOverview.vue") },
			{
				path: "commit/:sha([0-9a-f]{40,64})/signature",
				name: "commit-signature",
				component: () => import("./views/CommitSignatureView.vue"),
			},
			// The code spine: files at a ref, the history, and one change with its diff.
			{ path: "-/tree/:rest(.*)*", name: "code-tree", component: CodeView },
			{ path: "-/blob/:rest(.*)*", name: "code-blob", component: CodeView },
			{ path: "-/search", name: "code-search", component: () => import("./views/SearchView.vue") },
			{ path: "-/activity", name: "activity", component: () => import("./views/ActivityView.vue") },
			{ path: "-/changes", name: "changes", component: () => import("./views/ChangesView.vue") },
			{
				path: "-/change/:sha([0-9a-f]{7,64})",
				name: "change",
				component: () => import("./views/ChangeView.vue"),
				props: true,
			},
			// Every extension page, generically: the extension's id, then its page's route.
			{ path: "-/x/:ext/:rest(.*)*", name: "extension", component: ExtensionPage },
			// A tab's alias (`issues`, `boards`): the extension whose tab has that title.
			{ path: ":alias/:rest(.*)*", name: "extension-alias", component: ExtensionPage },
		],
	},
	{ path: "/:rest(.*)*", name: "not-found", component: () => import("./views/NotFoundView.vue") },
];

/** Pages a person the forge does not admit may still use: sign-in and approving `tt`. */
export const OPEN_TO_EVERYONE_SIGNED_IN = ["sign-in", "cli-login"];

/** Sends anonymous visitors to sign in, keeping where they were going. */
export const guard = (router: Router): void => {
	router.beforeEach(async (to) => {
		if (to.meta.public) return true;
		await loadAccount();
		if (account.status === "ready" && account.me?.anonymous) {
			return { name: "sign-in", query: { return_to: returnToFor(to.fullPath) } };
		}
		return true;
	});
};

export const router = createRouter({
	history: createWebHashHistory(),
	routes,
	scrollBehavior: (_to, _from, saved) => saved ?? { top: 0 },
});

guard(router);
