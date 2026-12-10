/**
 * Path routing and the tree (spec tree-navigation): every group and repository at its path,
 * repository pages after `/-/`, breadcrumbs by path, the sidebar tree with lazy expansion and
 * a jump field, and create controls for owners only.
 */
import { beforeEach, describe, expect, test } from "vitest";
import { nodeLocation, repoParams } from "../../lib/paths.ts";
import { sampleOwner, sampleParticipant, sampleReader, sampleState } from "../../lib/sandbox.ts";
import { treeNav } from "../../lib/tree-nav.ts";
import { appRouter, as, mountAt, settleUntil } from "../../test-utils.ts";
import App from "../../components/App.vue";

beforeEach(() => {
	globalThis.localStorage?.clear();
	treeNav.state.expanded.clear();
	treeNav.reset();
});

describe("routes", () => {
	const router = appRouter();
	test.each([
		["/acme", "node", { path: ["acme"] }],
		["/acme/platform/web", "node", { path: ["acme", "platform", "web"] }],
		["/acme/platform/web/-/tree/main/src", "code-tree", { org: ["acme", "platform"], repo: "web", rest: ["main", "src"] }],
		["/tools/-/changes", "changes", { repo: "tools" }],
		["/acme/api/-/issues/7", "extension-alias", { org: ["acme"], repo: "api", alias: "issues", rest: ["7"] }],
		["/acme/api/-/x/issues.tartan.rawkode.academy/new", "extension", { org: ["acme"], repo: "api" }],
		["/-/settings", "settings", {}],
	])("%s is %s", (path, name, params) => {
		const resolved = router.resolve(path);
		expect(resolved.name).toBe(name);
		expect(resolved.params).toMatchObject(params);
	});

	test("links are built from paths, nested or top-level", () => {
		expect(router.resolve(nodeLocation("acme/platform")).fullPath).toBe("/acme/platform");
		expect(router.resolve(nodeLocation("")).fullPath).toBe("/");
		expect(router.resolve({ name: "changes", params: repoParams("acme/platform", "web") }).fullPath).toBe(
			"/acme/platform/web/-/changes",
		);
		expect(router.resolve({ name: "changes", params: repoParams("", "tools") }).fullPath).toBe("/tools/-/changes");
	});
});

describe("pages", () => {
	test("a group lists its groups and repositories, and owners may create either", async () => {
		as(sampleOwner());
		const { wrapper } = await mountAt("/acme");
		await settleUntil(() => wrapper.find("[data-testid=group-children]").exists());
		const rows = wrapper.findAll("[data-testid=group-children] a").map((a) => [a.text().trim(), a.attributes("href")]);
		expect(rows).toEqual([
			["platform", "/acme/platform"],
			["api", "/acme/api"],
		]);
		const labels = wrapper.findAll("button").map((b) => b.text().trim());
		expect(labels).toContain("New group");
		expect(labels).toContain("New repository");
	});

	test.each([
		["reader", sampleReader],
		["participant", sampleParticipant],
	])("a %s sees no create controls", async (_who, me) => {
		as(me());
		const { wrapper } = await mountAt("/acme");
		await settleUntil(() => wrapper.find("[data-testid=group-children]").exists());
		const labels = wrapper.findAll("button").map((b) => b.text().trim());
		expect(labels).not.toContain("New group");
		expect(labels).not.toContain("New repository");
	});

	test("an owner creates a nested group and lands on it", async () => {
		const { state } = as(sampleOwner());
		const { wrapper, router } = await mountAt("/acme/platform");
		await settleUntil(() => wrapper.text().includes("New group"));
		await wrapper.findAll("button").find((b) => b.text().includes("New group"))!.trigger("click");
		await wrapper.find("form input").setValue("tools");
		await wrapper.find("form").trigger("submit");
		await settleUntil(() => router.currentRoute.value.fullPath === "/acme/platform/tools");
		expect(router.currentRoute.value.fullPath).toBe("/acme/platform/tools");
		expect(state.orgs.get("acme")!.groups.get("platform")!.groups.has("tools")).toBe(true);
	});

	test("an owner creates a top-level repository from the home page and lands on it", async () => {
		const { state } = as(sampleOwner());
		const { wrapper, router } = await mountAt("/");
		await settleUntil(() => wrapper.text().includes("New repository"));
		await wrapper.findAll("button").find((b) => b.text().includes("New repository"))!.trigger("click");
		await wrapper.find("form input").setValue("handbook");
		await wrapper.find("form").trigger("submit");
		await settleUntil(() => router.currentRoute.value.fullPath === "/handbook");
		expect(router.currentRoute.value.fullPath).toBe("/handbook");
		expect(state.repos.has("handbook")).toBe(true);
	});

	test.each([
		["reader", sampleReader],
		["participant", sampleParticipant],
	])("a %s sees no create controls on the home page", async (_who, me) => {
		as(me());
		const { wrapper } = await mountAt("/");
		await settleUntil(() => wrapper.text().includes("acme"));
		const labels = wrapper.findAll("button").map((b) => b.text().trim());
		expect(labels).not.toContain("New group");
		expect(labels).not.toContain("New repository");
	});

	test("a nested repository's path opens its overview, with its groups as breadcrumbs", async () => {
		as(sampleOwner());
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.text().includes("Overview"));
		const crumbs = wrapper.findAll("[data-testid=breadcrumbs] a").map((a) => [a.text(), a.attributes("href")]);
		expect(crumbs).toEqual([
			["acme", "/acme"],
			["platform", "/acme/platform"],
			["web", "/acme/platform/web"],
		]);
		const tabs = wrapper.findAll("nav[aria-label=Repository] a").map((a) => a.attributes("href"));
		expect(tabs).toContain("/acme/platform/web/-/tree");
		expect(tabs).toContain("/acme/platform/web/-/changes");
	});

	test("a path that names nothing says so, with a way back to its parent", async () => {
		as(sampleOwner());
		const { wrapper } = await mountAt("/acme/platform/nope");
		await settleUntil(() => wrapper.find("[data-missing]").exists());
		expect(wrapper.find("[data-missing]").text()).toContain("acme/platform/nope");
		expect(wrapper.find("[data-missing] a").attributes("href")).toBe("/acme/platform");
	});
});

describe("the sidebar tree", () => {
	test("expands the groups above the page, highlights it, and keeps expansion per browser", async () => {
		as(sampleOwner());
		const { wrapper } = await mountAt("/acme/platform/web", App);
		await settleUntil(() => wrapper.find("[data-testid='tree-link-acme/platform/web']").exists());
		const current = wrapper.find("[role=tree] [aria-current=page]");
		expect(current.find("a").attributes("href")).toBe("/acme/platform/web");
		expect(wrapper.find("[data-testid='tree-link-acme/api']").exists()).toBe(true);
		expect(JSON.parse(globalThis.localStorage.getItem("tartan.tree.expanded") ?? "[]")).toEqual(["acme", "acme/platform"]);

		// Collapsing a group hides its children and is remembered.
		await wrapper.find("[data-testid='tree-toggle-acme/platform']").trigger("click");
		expect(wrapper.find("[data-testid='tree-link-acme/platform/web']").exists()).toBe(false);
		expect(JSON.parse(globalThis.localStorage.getItem("tartan.tree.expanded") ?? "[]")).toEqual(["acme"]);
	});

	test("lists a group's children only when it is expanded", async () => {
		const { calls } = as(sampleOwner());
		const { wrapper } = await mountAt("/", App);
		await settleUntil(() => wrapper.find("[data-testid='tree-link-acme']").exists());
		expect(calls.filter((c) => c === "GET /-/api/tree/acme")).toHaveLength(0);
		await wrapper.find("[data-testid='tree-toggle-acme']").trigger("click");
		await settleUntil(() => wrapper.find("[data-testid='tree-link-acme/platform']").exists());
		expect(calls.filter((c) => c === "GET /-/api/tree/acme")).toHaveLength(1);
	});

	test("the jump field goes to a path, or to the match of an abbreviation", async () => {
		as(sampleOwner());
		const { wrapper, router } = await mountAt("/", App);
		const jump = wrapper.find<HTMLInputElement>("[data-testid=tree-jump]");
		await jump.trigger("focus");
		await jump.setValue("acme/p");
		await settleUntil(() => wrapper.findAll("#tree-nav-matches button").length > 0);
		expect(wrapper.findAll("#tree-nav-matches button").map((b) => b.text())).toEqual([
			"acme/platform",
			"acme/platform/web",
		]);
		await jump.setValue("/acme/platform/");
		await jump.element.form!.dispatchEvent(new Event("submit"));
		await settleUntil(() => router.currentRoute.value.fullPath === "/acme/platform");
		expect(router.currentRoute.value.fullPath).toBe("/acme/platform");

		await jump.setValue("a/p/w");
		await settleUntil(() => wrapper.find("[data-testid='tree-match-acme/platform/web']").exists());
		await wrapper.find("[data-testid='tree-match-acme/platform/web']").trigger("click");
		await settleUntil(() => router.currentRoute.value.fullPath === "/acme/platform/web");
		expect(router.currentRoute.value.fullPath).toBe("/acme/platform/web");
	});

	test("rows show open issues rolled up, and the heading the total", async () => {
		as(sampleOwner());
		const { wrapper } = await mountAt("/acme", App);
		await settleUntil(() => wrapper.find("[data-testid='tree-toggle-acme']").exists(), 20_000);
		await wrapper.find("[data-testid='tree-toggle-acme']").trigger("click");
		await settleUntil(() => wrapper.find("[data-testid='tree-count-acme/api']").exists(), 20_000);
		const count = (path: string) => Number(wrapper.find(`[data-testid='tree-count-${path}']`).text());
		const api = count("acme/api");
		expect(api).toBeGreaterThan(0);
		expect(count("acme/platform")).toBe(0);
		expect(count("acme")).toBe(api);
		expect(wrapper.find("[data-testid=tree-total]").text()).toBe(`${api} open`);
		await settleUntil(() => wrapper.find("[data-testid='open-issues-acme/api']").exists());
		expect(wrapper.find("[data-testid='open-issues-acme/api']").text()).toBe(`${api} open issues`);
	}, 30_000);
});

test("a participant sees what they may do instead of the read-only notice", async () => {
	as(sampleParticipant());
	const { wrapper } = await mountAt("/acme", App);
	expect(wrapper.find("[data-participant-notice]").text()).toContain("open issues and comment");
	expect(wrapper.find("[data-read-only-notice]").exists()).toBe(false);
});
