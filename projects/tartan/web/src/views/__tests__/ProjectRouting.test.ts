/**
 * Monorepo projects in the web (spec monorepo-projects): a repository with two or more cuenv
 * projects lists them in the repository browser, by cuenv group, and gains a project switcher, each project has its own
 * overview and extension pages below `/-/p/<name>`, and a repository with one project or none
 * looks as it always has.
 */
import { beforeEach, describe, expect, test } from "vitest";
import { basePath } from "../../lib/contributions.ts";
import { projectLocation, repoLocation, scopeOf, unscope } from "../../lib/paths.ts";
import { sampleOwner, sampleReader, sampleState } from "../../lib/sandbox.ts";
import { SAMPLE_COMMITS } from "../../lib/sandbox/code.ts";
import type { ProjectInfo } from "../../lib/types.ts";
import { treeNav } from "../../lib/tree-nav.ts";
import { appRouter, as, mountAt, settleUntil } from "../../test-utils.ts";
import App from "../../components/App.vue";

beforeEach(() => {
	globalThis.localStorage?.clear();
	treeNav.state.expanded.clear();
	treeNav.reset();
});

const project = (name: string, root: string): ProjectInfo => ({
	name,
	root,
	sha: "a".repeat(40),
	installations: [{ project: name, installation_id: `inst-${name}`, extension_id: "issues.tartan.rawkode.academy", version: "0.10.0", digest: "d" }],
});

/** The sample state, with acme/platform/web holding `projects`. */
const withProjects = (projects: ProjectInfo[]) => {
	const state = sampleState();
	const web = state.orgs.get("acme")!.groups.get("platform")!.repos.get("web")!;
	web.projects = projects;
	return state;
};

describe("routes", () => {
	const router = appRouter();
	test.each([
		["/acme/mono/-/p/web", "project", { org: ["acme"], repo: "mono", project: "web" }],
		["/acme/mono/-/p/web/x/issues.tartan.rawkode.academy/7", "project-extension", { repo: "mono", project: "web", ext: "issues.tartan.rawkode.academy", rest: ["7"] }],
		["/acme/mono/-/p/rawkode-chat/issues/7", "project-extension-alias", { project: "rawkode-chat", alias: "issues", rest: ["7"] }],
		["/acme/mono/-/issues/7", "extension-alias", { alias: "issues" }],
	])("%s is %s", (path, name, params) => {
		const resolved = router.resolve(path);
		expect(resolved.name).toBe(name);
		expect(resolved.params).toMatchObject(params);
	});

	test("a project's scope reads back and links to its pages", () => {
		expect(scopeOf("mono", null)).toBe("mono");
		expect(unscope(scopeOf("mono", "web"))).toEqual({ repo: "mono", project: "web" });
		expect(unscope("mono")).toEqual({ repo: "mono", project: null });
		expect(router.resolve(projectLocation("acme", "mono", "web")).fullPath).toBe("/acme/mono/-/p/web");
		expect(router.resolve(repoLocation("acme", scopeOf("mono", "web"))).fullPath).toBe("/acme/mono/-/p/web");
		expect(router.resolve(repoLocation("acme", "mono")).fullPath).toBe("/acme/mono");
		expect(basePath(undefined, "acme", scopeOf("mono", "web"), "issues.x")).toBe("/acme/mono/-/p/web/x/issues.x");
		expect(basePath(undefined, "acme", "mono", "issues.x")).toBe("/acme/mono/-/x/issues.x");
	});
});

describe("pages", () => {
	test("a repository with several projects lands on its overview and lists them in the tree, with a switcher", async () => {
		const { calls } = as(sampleOwner(), withProjects([project("api", "services/api"), project("site", "site"), project("tools", "")]));
		const { wrapper } = await mountAt("/acme/platform/web", App, { browse: true });
		const tree = "[data-testid='tree-repo-acme/platform/web']";
		await settleUntil(() => wrapper.findAll(`${tree} a`).length === 3);
		const links = wrapper.findAll(`${tree} a`).map((a) => [a.text().trim(), a.attributes("href")]);
		expect(links).toEqual([
			["api", "/acme/platform/web/-/p/api"],
			["site", "/acme/platform/web/-/p/site"],
			["tools", "/acme/platform/web/-/p/tools"],
		]);
		await settleUntil(() => wrapper.find("[data-testid=project-switcher]").exists());
		expect(wrapper.find("[data-testid=project-index]").exists()).toBe(false);
		expect(calls.filter((c) => c === "GET /-/api/tree/acme/platform/web/-/projects")).toHaveLength(1);
		wrapper.unmount();
	});

	test("a project's configured image appears in the tree and in its header", async () => {
		const image = "https://example.com/api.svg";
		as(sampleOwner(), withProjects([{ ...project("api", "services/api"), image }, project("site", "site")]));
		const index = await mountAt("/acme/platform/web", App, { browse: true });
		await settleUntil(() => index.wrapper.find("[data-testid='tree-project-acme/platform/web/-/p/api']").exists());
		expect(index.wrapper.find(`[data-testid='tree-project-acme/platform/web/-/p/api'] img[src="${image}"]`).exists()).toBe(true);
		expect(index.wrapper.find("[data-testid='tree-project-acme/platform/web/-/p/site'] img").exists()).toBe(false);
		index.wrapper.unmount();

		const page = await mountAt("/acme/platform/web/-/p/api", App);
		await settleUntil(() => page.wrapper.find(`[data-testid=repo-identity] img[src="${image}"]`).exists());
		expect(page.wrapper.find(`[data-testid=repo-identity] img[src="${image}"]`).exists()).toBe(true);
		page.wrapper.unmount();
	});

	test("the tree lists projects once discovery completes", async () => {
		const state = withProjects([]);
		const repo = state.orgs.get("acme")!.groups.get("platform")!.repos.get("web")!;
		const commit = SAMPLE_COMMITS[0]!.sha;
		const report = { commit, mapCommit: null, count: 0, problemCount: 0, problems: [] };
		repo.config = {
			applied: { commit }, pending: { commit, waiting_on: "evaluation" },
			projects: { state: "pending", ...report },
		};
		as(sampleOwner(), state);
		const { wrapper } = await mountAt("/acme/platform/web", App, { browse: true });
		await settleUntil(() => wrapper.text().includes("Indexing cuenv projects"));
		expect(wrapper.get("[data-testid=project-map]").text()).toContain("Indexing cuenv projects");
		expect(wrapper.find("[data-testid='tree-project-acme/platform/web/-/p/site']").exists()).toBe(false);
		repo.projects = [project("api", "apps/api"), project("site", "site")];
		repo.config = {
			applied: { commit }, pending: null,
			projects: { ...report, state: "ready", count: 2, mapCommit: repo.projects[0]!.sha },
		};
		await settleUntil(() => wrapper.find("[data-testid='tree-project-acme/platform/web/-/p/site']").exists(), 6500);
		expect(wrapper.get("[data-testid=project-map]").text()).toContain("Verified for main");
		wrapper.unmount();
	}, 12000);

	test("a failed discovery is visible even without a single project", async () => {
		const state = withProjects([]);
		const repo = state.orgs.get("acme")!.groups.get("platform")!.repos.get("web")!;
		const commit = SAMPLE_COMMITS[0]!.sha;
		repo.config = {
			applied: { commit }, pending: null, projects: {
				state: "refused", commit, mapCommit: null, count: 0, problemCount: 1,
				problems: ["The module exceeds the file limit."],
			},
		};
		as(sampleReader(), state);
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.text().includes("Project discovery failed"));
		const map = wrapper.get("[data-testid=project-map]");
		expect(map.text()).toContain("The module exceeds the file limit.");
		expect(map.get("a").attributes("href")).toContain("/-/change/");
		expect(map.find('a[href="/acme/platform/web/-/activity"]').exists()).toBe(true);
		wrapper.unmount();
	});

	test("the tree puts projects under their cuenv groups, ungrouped ones last", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("site", "apps/web"), group: "Academy", displayName: "Website" },
			{ ...project("portal", "apps/docs"), group: "Docs", displayName: "Portal" },
			project("tools", "scripts"),
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App, { browse: true });
		const tree = "[data-testid='tree-repo-acme/platform/web']";
		await settleUntil(() => wrapper.find("[data-testid='tree-toggle-acme/platform/web/-/g/Academy']").exists());
		const rows = () => wrapper.get(tree).findAll(":scope > li").map((li) => li.text().trim());
		expect(rows()).toEqual(["Academy1", "Docs1", "tools"]);
		expect(wrapper.find("[data-testid='tree-project-acme/platform/web/-/p/site']").exists()).toBe(false);
		await wrapper.get("[data-testid='tree-toggle-acme/platform/web/-/g/Academy']").trigger("click");
		const site = wrapper.get("[data-testid='tree-project-acme/platform/web/-/p/site']");
		expect(site.text()).toBe("Website");
		expect(site.attributes("href")).toBe("/acme/platform/web/-/p/site");
		wrapper.unmount();
	});

	test("a project's page opens its group and row, which lists the project's tabs", async () => {
		const { calls } = as(sampleOwner(), withProjects([
			{ ...project("api", "services/api"), group: "Services" },
			project("site", "site"),
		]));
		const { wrapper } = await mountAt("/acme/platform/web/-/p/api", App, { browse: true });
		await settleUntil(() => wrapper.find("[data-testid='tree-project-acme/platform/web/-/p/api']").exists());
		const row = wrapper.get("[data-testid='tree-project-acme/platform/web/-/p/api']").element.closest("li")!;
		expect(row.getAttribute("aria-current")).toBe("page");
		expect(row.getAttribute("aria-expanded")).toBe("true");
		await settleUntil(() => row.querySelectorAll("[data-testid^='tree-tab-']").length > 0, 2000);
		const tabs = [...row.querySelectorAll("[data-testid^='tree-tab-']")].map((a) => a.getAttribute("href"));
		expect(tabs.every((href) => href?.startsWith("/acme/platform/web/-/p/api/"))).toBe(true);
		expect(calls).toContain("GET /-/api/tree/acme/platform/web/-/projects/api/contributions");
		wrapper.unmount();
	});

	test("project switcher renders grouped headings when projects have groups", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("site", "apps/web"), group: "Academy", displayName: "Website" },
			{ ...project("portal", "apps/docs"), group: "Docs", displayName: "Portal" },
			project("tools", "scripts"),
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-switcher]").exists());
		await wrapper.get("[data-testid=project-switcher] button").trigger("click");
		await settleUntil(() => document.querySelectorAll("[role=group]").length > 0);
		const labels = [...document.querySelectorAll("[role=group] > div:first-child")]
			.map((el) => el.textContent?.trim())
			.filter(Boolean);
		expect(labels).toEqual(expect.arrayContaining(["Academy", "Docs", "Ungrouped"]));
		wrapper.unmount();
	});

	test("owners can compare main at the repository root", async () => {
		as(sampleOwner());
		const { wrapper } = await mountAt("/acme/api", App);
		await settleUntil(() => wrapper.find("[data-testid=github-imports]").exists());
		await wrapper.get("[data-testid=github-imports]").trigger("click");
		const link = () => document.querySelector("[data-testid=refresh-main]");
		await settleUntil(() => Boolean(link()));
		expect(appRouter().resolve(link()!.getAttribute("href")!).query).toEqual({ refresh: "acme/api" });
		expect(document.querySelector("[data-testid=import-issues]")).not.toBeNull();
		wrapper.unmount();
	});

	test("a project's page reaches the project's installations", async () => {
		const { calls } = as(sampleOwner(), withProjects([project("api", "services/api"), project("site", "site")]));
		const { wrapper } = await mountAt("/acme/platform/web/-/p/api", App);
		await settleUntil(() => wrapper.find("[data-testid=project-overview]").exists());
		expect(wrapper.find("[data-testid=project-overview]").text()).toContain("services/api");
		expect(calls).toContain("GET /-/api/tree/acme/platform/web/-/projects/api/contributions");
		expect(wrapper.get("[data-testid=page-work]").text()).toContain("0.10.0");
		const href = wrapper.get("[data-testid=import-issues]").attributes("href")!;
		expect(appRouter().resolve(href).query).toEqual({ issues: "acme/platform/web", project: "api" });
		expect(wrapper.find("[data-testid=github-imports]").exists()).toBe(false);
		expect(calls).not.toContain("GET /-/api/tree/acme/platform/web/-/projects/api/extensions");
		expect(calls).not.toContain("GET /-/api/tree/acme/platform/web/-/contributions");
		wrapper.unmount();
	});

	test("an unknown project is not found", async () => {
		as(sampleOwner(), withProjects([project("api", "services/api"), project("site", "site")]));
		const { wrapper } = await mountAt("/acme/platform/web/-/p/nope", App);
		await settleUntil(() => wrapper.text().includes("project nope"));
		expect(wrapper.find("[data-testid=project-overview]").exists()).toBe(false);
		wrapper.unmount();
	});

	test.each([[[]], [[project("only", "")]]])("a repository with %# projects looks as before", async (projects) => {
		as(sampleOwner(), withProjects(projects));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		// The mobile side switch also says “Overview” before the repository has loaded.
		const activeTab = "nav[aria-label=Repository] [aria-current=page]";
		await settleUntil(() => wrapper.find(activeTab).exists());
		expect(wrapper.get(activeTab).text()).toBe("Overview");
		expect(wrapper.find("[data-testid='tree-repo-acme/platform/web']").exists()).toBe(false);
		expect(wrapper.find("[data-testid=project-switcher]").exists()).toBe(false);
		wrapper.unmount();
	});

	test.each([
		["an owner, with somewhere to move it", "owner", true, true],
		["a reader", "reader", true, false],
		["an owner, with nowhere to move it", "owner", false, false],
	] as const)("the issue page offers a move to %s", async (_, who, withProjects, offered) => {
		const state = sampleState();
		if (withProjects) {
			state.orgs.get("acme")!.repos.get("api")!.projects = [project("server", "server"), project("site", "site")];
		}
		const { calls } = as(who === "owner" ? sampleOwner() : sampleReader(), state);
		const { wrapper } = await mountAt("/acme/api/-/issues/1");
		await settleUntil(() => wrapper.text().includes("Accept pushes over HTTP/2"));
		await settleUntil(() => wrapper.find("[data-testid=move-issue]").exists(), offered ? 5000 : 300);
		expect(wrapper.find("[data-testid=move-issue]").exists()).toBe(offered);
		expect(calls.filter((call) => call.endsWith("/-/extensions"))).toHaveLength(who === "owner" ? 1 : 0);
		wrapper.unmount();
	});
});
