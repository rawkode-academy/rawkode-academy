/**
 * Monorepo projects in the web (spec monorepo-projects): a repository with two or more cuenv
 * projects lands on its project index and gains a project switcher, each project has its own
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
	test("a repository with several projects lands on their index, with a switcher", async () => {
		const { calls } = as(sampleOwner(), withProjects([project("api", "services/api"), project("site", "site"), project("tools", "")]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists());
		const links = wrapper.findAll("[data-testid=project-index] a").map((a) => [a.text().trim(), a.attributes("href")]);
		expect(links).toEqual([
			["api", "/acme/platform/web/-/p/api"],
			["site", "/acme/platform/web/-/p/site"],
			["tools", "/acme/platform/web/-/p/tools"],
		]);
		expect(wrapper.find("[data-testid=project-switcher]").exists()).toBe(true);
		expect(calls).toContain("GET /-/api/tree/acme/platform/web/-/projects");
		wrapper.unmount();
	});

	test("a project's configured image appears on its card and in its header", async () => {
		const image = "https://example.com/api.svg";
		as(sampleOwner(), withProjects([{ ...project("api", "services/api"), image }, project("site", "site")]));
		const index = await mountAt("/acme/platform/web", App);
		await settleUntil(() => index.wrapper.find("[data-testid=project-api]").exists());
		expect(index.wrapper.find(`[data-testid=project-api] img[src="${image}"]`).exists()).toBe(true);
		expect(index.wrapper.find("[data-testid=project-site] img").exists()).toBe(false);
		index.wrapper.unmount();

		const page = await mountAt("/acme/platform/web/-/p/api", App);
		await settleUntil(() => page.wrapper.find(`[data-testid=repo-identity] img[src="${image}"]`).exists());
		expect(page.wrapper.find(`[data-testid=repo-identity] img[src="${image}"]`).exists()).toBe(true);
		page.wrapper.unmount();
	});

	test("project indexing automatically replaces an empty overview when discovery completes", async () => {
		const state = withProjects([]);
		const repo = state.orgs.get("acme")!.groups.get("platform")!.repos.get("web")!;
		const commit = SAMPLE_COMMITS[0]!.sha;
		const report = { commit, mapCommit: null, count: 0, problemCount: 0, problems: [] };
		repo.config = {
			applied: { commit }, pending: { commit, waiting_on: "evaluation" },
			projects: { state: "pending", ...report },
		};
		const { calls } = as(sampleOwner(), state);
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.text().includes("Indexing cuenv projects"));
		expect(wrapper.get("[data-testid=project-map]").text()).toContain("Indexing cuenv projects");
		expect(wrapper.find("[data-testid=project-index]").exists()).toBe(false);
		repo.projects = [project("api", "apps/api"), project("site", "site")];
		repo.config = {
			applied: { commit }, pending: null,
			projects: { ...report, state: "ready", count: 2, mapCommit: repo.projects[0]!.sha },
		};
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists(), 6500);
		expect(wrapper.get("[data-testid=project-index]").text()).toContain("site");
		expect(wrapper.get("[data-testid=project-map]").text()).toContain("Verified for main");
		expect(calls.filter((c) => c.endsWith("/-/projects"))).toHaveLength(2);
		expect(calls.filter((c) => c.endsWith("/-/code/refs"))).toHaveLength(1);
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

	test("filtering by open work preserves a direct link to the project installation", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("site", "apps/web"), open_issues: 3, displayName: "Website" },
			{ ...project("docs", "apps/docs"), open_issues: 0 },
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists());
		const index = wrapper.get("[data-testid=project-index]");
		const work = index.get("button[aria-pressed]");
		expect(work.text()).toContain("3 open issues");
		await work.trigger("click");
		expect(index.find("[data-testid=project-docs]").exists()).toBe(false);
		expect(index.get("a[aria-label='Open issues in Website (3)']").attributes("href"))
			.toContain("/acme/platform/web/-/p/site/x/issues.tartan.rawkode.academy");
		await work.trigger("click");
		expect(index.find("[data-testid=project-docs]").exists()).toBe(true);
		wrapper.unmount();
	});

	test("groups display names and filters by group, title or stable name", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("site", "apps/web"), group: "Academy", displayName: "Website" },
			{ ...project("portal", "apps/docs"), group: "Docs", displayName: "Website" },
			project("tools", "scripts"),
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists());
		const index = wrapper.get("[data-testid=project-index]");
		expect(index.findAll("h2").map((h) => h.text())).toEqual(["Academy", "Docs", "Ungrouped"]);
		const filter = index.get("input");
		await filter.setValue("ACADEMY");
		expect(index.findAll("a")).toHaveLength(1);
		expect(index.get("a").text()).toBe("Website");
		expect(index.get("a").attributes("href")).toBe("/acme/platform/web/-/p/site");
		await filter.setValue("website");
		expect(index.findAll("a")).toHaveLength(2);
		await filter.setValue("portal");
		expect(index.get("h2").text()).toBe("Docs");
		wrapper.unmount();
	});

	test("group navigator focuses a group, syncs ?group= in the URL, and returns to all groups", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("site", "apps/web"), group: "Academy", displayName: "Website" },
			{ ...project("portal", "apps/docs"), group: "Docs", displayName: "Portal" },
			project("tools", "scripts"),
		]));
		const { wrapper, router } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-groups]").exists());
		const nav = wrapper.get("[data-testid=project-groups]");
		const academyBtn = nav.findAll("button").find((b) => b.text().includes("Academy"))!;
		await academyBtn.trigger("click");
		await settleUntil(() => router.currentRoute.value.query.group === "Academy");
		const index = wrapper.get("[data-testid=project-index]");
		expect(index.findAll("h2").map((h) => h.text())).toEqual(["Academy"]);
		expect(index.find("[data-testid=project-site]").exists()).toBe(true);
		expect(index.find("[data-testid=project-portal]").exists()).toBe(false);
		const allBtn = index.findAll("button").find((b) => b.text().includes("All groups"))!;
		await allBtn.trigger("click");
		await settleUntil(() => router.currentRoute.value.query.group === undefined);
		expect(index.findAll("h2").map((h) => h.text())).toEqual(["Academy", "Docs", "Ungrouped"]);
		wrapper.unmount();
	});

	test("groups can collapse and expand, and filtering auto-expands matches", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("site", "apps/web"), group: "Academy", displayName: "Website" },
			{ ...project("portal", "apps/docs"), group: "Docs", displayName: "Portal" },
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists());
		const index = wrapper.get("[data-testid=project-index]");
		const academyToggle = index.get("button[aria-expanded]");
		expect(academyToggle.attributes("aria-expanded")).toBe("true");
		await academyToggle.trigger("click");
		expect(academyToggle.attributes("aria-expanded")).toBe("false");
		expect(index.find("[data-testid=project-site]").exists()).toBe(false);
		const filter = index.get("input");
		await filter.setValue("website");
		expect(index.find("[data-testid=project-site]").exists()).toBe(true);
		await filter.setValue("");
		expect(index.find("[data-testid=project-site]").exists()).toBe(false);
		wrapper.unmount();
	});

	test("sorting by issues orders projects within each group by open_issues descending", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("alpha", "apps/alpha"), group: "Platform", displayName: "Alpha", open_issues: 1 },
			{ ...project("beta", "apps/beta"), group: "Platform", displayName: "Beta", open_issues: 7 },
			{ ...project("gamma", "apps/gamma"), group: "Platform", displayName: "Gamma", open_issues: 3 },
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists());
		const index = wrapper.get("[data-testid=project-index]");
		const cards = () => index.findAll("li[data-testid^='project-']").map((li) => li.attributes("data-testid"));
		expect(cards()).toEqual(["project-alpha", "project-beta", "project-gamma"]);
		const issuesRadio = index.findAll("[role=radio]").find((b) => b.text().trim() === "Issues")!;
		await issuesRadio.trigger("click");
		expect(issuesRadio.attributes("aria-checked")).toBe("true");
		expect(cards()).toEqual(["project-beta", "project-gamma", "project-alpha"]);
		wrapper.unmount();
	});

	test("shared group root prefix moves to the group header while cards keep full path in title", async () => {
		as(sampleOwner(), withProjects([
			{ ...project("videos", "projects/rawkode.academy/platform/videos"), group: "Platform", displayName: "Videos" },
			{ ...project("episodes", "projects/rawkode.academy/platform/episodes"), group: "Platform", displayName: "Episodes" },
		]));
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid=project-index]").exists());
		const index = wrapper.get("[data-testid=project-index]");
		expect(index.get("code").text()).toBe("projects/rawkode.academy/platform/");
		const videosCard = index.get("[data-testid=project-videos]");
		const rootSpan = videosCard.get("[title='projects/rawkode.academy/platform/videos']");
		expect(rootSpan.text()).toBe("videos");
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
		expect(wrapper.get("[data-testid=project-overview]").text()).toContain("0.10.0");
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
		await settleUntil(() => wrapper.text().includes("Overview"));
		expect(wrapper.find("[data-testid=project-index]").exists()).toBe(false);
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
