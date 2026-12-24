import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, expect, test, vi } from "vitest";
import { ApiError } from "../../../lib/api.ts";
import { client, registry } from "../../../lib/client.ts";
import type { NodeOf } from "../../../lib/tartan-ui.ts";
import UiRenderer from "../UiRenderer.vue";
import { fakeContext, router } from "./context.ts";

const library: NodeOf<"markdownLibrary"> = {
	t: "markdownLibrary",
	title: "OpenSpec",
	collections: [
		{ label: "Specs", path: "openspec/specs", index: "spec.md" },
		{ label: "Changes", path: "openspec/changes", index: "proposal.md", exclude: "archive",
			nested: { path: "specs", index: "spec.md" } },
		{ label: "Archive", path: "openspec/changes/archive", index: "proposal.md", newestFirst: true },
	],
};
const listing: Record<string, string[]> = {
	"openspec/specs": ["search", "access-tokens"],
	"openspec/specs/access-tokens": ["spec.md"],
	"openspec/specs/search": ["spec.md"],
	"openspec/changes": ["archive", "improve-search"],
	"openspec/changes/improve-search": ["design.md", "proposal.md", "specs", "tasks.md"],
	"openspec/changes/improve-search/specs": ["search"],
	"openspec/changes/archive": ["2025-old", "2026-new"],
	"openspec/changes/archive/2026-new": ["proposal.md"],
};
afterEach(() => vi.restoreAllMocks());

async function open(url = "/", empty = false, project = false) {
	const prefix = project ? "projects/tartan/" : "";
	const node = { ...library, collections: library.collections.map(c => ({ ...c, path: prefix + c.path })) };
	const r = router();
	r.addRoute({ path: "/:org*/:repo/-/blob/:rest*", name: "code-blob", component: { template: "<div />" } });
	await r.push(url);
	const head = { name: "main", sha: "abcdef123" };
	vi.spyOn(client.code, "refs").mockResolvedValue({ head: empty ? null : head });
	vi.spyOn(client.code, "tree").mockImplementation(async (_org, _repo, sha, path) => ({
		path, ref: sha, sha,
		entries: (listing[path.slice(prefix.length)] ?? []).map(name => ({
			name, sha, size: 0, mode: "", type: name.endsWith(".md") ? "blob" : "tree",
		})),
	}));
	const blob = vi.spyOn(client.code, "blob").mockImplementation(async (_org, _repo, sha, path) => ({
		path, ref: sha, sha, name: path, size: 100,
		contents: "# Title\n\n### Requirement: Find\n\n#### Scenario: Results\n\n<script>bad()</script>",
	}));
	const w = mount(UiRenderer, {
		props: { doc: { v: 2, root: node }, ctx: fakeContext({ repo: project ? "api/-/p/tartan" : "api" }) },
		global: { plugins: [r] },
	});
	await vi.dynamicImportSettled();
	await flushPromises();
	const follow = async (name: string) => {
		await w.findAll("a").find(a => a.text() === name)!.trigger("click");
		await flushPromises();
	};
	return { w, blob, follow, r };
}

test("filters by name, renders sanitized Markdown and keeps navigation on one commit", async () => {
	const { w, blob, follow, r } = await open();
	expect(w.get("article h3").text()).toBe("Requirement: Find");
	expect(w.findAll("option")).toHaveLength(3);
	expect(w.find("script").exists()).toBe(false);
	await w.get("input").setValue("SEARCH");
	expect(w.findAll("aside a").map(a => a.text())).toEqual(["search"]);
	await follow("search");
	expect(r.currentRoute.value.query.folder).toBe("search");
	expect(blob).toHaveBeenLastCalledWith("acme", "api", "abcdef123", "openspec/specs/search/spec.md", expect.anything());
	await follow("Changes");
	expect(w.findAll("aside a").map(a => a.text())).toEqual(["improve search"]);
	expect(w.get("article").text()).toContain("improve-search/proposal.md");
	await follow("search");
	expect(w.get("article").text()).toContain("improve-search/specs/search/spec.md");
	await follow("Archive");
	expect(w.get("article").text()).toContain("2026-new/proposal.md");
	expect(client.code.refs).toHaveBeenCalledTimes(1);
});

test("a shared link only selects a file from the listing", async () => {
	const { w, blob, r } = await open("/?collection=openspec/changes&folder=improve-search&file=tasks.md");
	expect(w.get("article").text()).toContain("improve-search/tasks.md");
	await r.push({ query: { ...r.currentRoute.value.query, file: "../private.md" } });
	await flushPromises();
	expect(w.text()).toContain("No matching Markdown");
	expect(blob).toHaveBeenCalledTimes(1);
});

test("an empty repository needs no tree or blob requests", async () => {
	const { w, blob } = await open("/", true);
	expect(w.text()).toContain("No documents found");
	expect(client.code.tree).not.toHaveBeenCalled();
	expect(blob).not.toHaveBeenCalled();
});

test("project installations read project files through the parent repository", async () => {
	const { w, blob } = await open("/", false, true);
	expect(blob).toHaveBeenCalledWith("acme", "api", "abcdef123",
		"projects/tartan/openspec/specs/access-tokens/spec.md", expect.anything());
	expect(w.get("article a").attributes("href")).toBe("/acme/api/-/blob/abcdef123/projects/tartan/openspec/specs/access-tokens/spec.md");
});

const inFlight: NodeOf<"markdownLibrary"> = {
	t: "markdownLibrary",
	title: "OpenSpec",
	collections: [
		{ label: "Changes", path: "openspec/changes", index: "proposal.md", exclude: "archive",
			branches: true, progress: "tasks.md" },
		{ label: "Archive", path: "openspec/changes/archive", index: "proposal.md", newestFirst: true },
	],
	outline: { label: "Decisions", file: "design.md", section: "Decisions",
		from: ["openspec/changes", "openspec/changes/archive"] },
};
// Trees and files per commit: `main` on the default branch, `feat1` on branch `add-search`.
const trees: Record<string, Record<string, string[]>> = {
	main: {
		"openspec/changes": ["archive", "improve-search"],
		"openspec/changes/improve-search": ["design.md", "proposal.md", "tasks.md"],
		"openspec/changes/archive": ["2026-01-01-old"],
	},
	feat1: {
		"openspec/changes": ["archive", "add-search", "improve-search"],
		"openspec/changes/add-search": ["proposal.md", "tasks.md"],
	},
};
const contents: Record<string, string> = {
	"main:openspec/changes/improve-search/tasks.md": "- [x] one\n- [ ] two\n- [ ] three\n",
	"main:openspec/changes/improve-search/design.md": "## Decisions\n\n### Use one index\n\nText.\n\n## Risks\n",
	"main:openspec/changes/improve-search/proposal.md": "# Improve search",
	"main:openspec/changes/archive/2026-01-01-old/design.md": "## Decisions\n### Keep it simple\n",
	"feat1:openspec/changes/add-search/tasks.md": "- [x] a\n- [x] b\n",
	"feat1:openspec/changes/add-search/proposal.md": "# Add search",
};

async function openInFlight(url = "/", node = inFlight, ctx: Parameters<typeof fakeContext>[0] = {}) {
	const r = router();
	r.addRoute({ path: "/:org*/:repo/-/blob/:rest*", name: "code-blob", component: { template: "<div />" } });
	await r.push(url);
	vi.spyOn(client.code, "refs").mockResolvedValue({ head: { name: "trunk", sha: "main" } });
	const branches = vi.spyOn(client.code, "listRefs").mockResolvedValue({ more: false, refs: [
		{ name: "add-search", sha: "feat1" }, { name: "trunk", sha: "main" }, { name: "same", sha: "main" },
	] });
	const tree = vi.spyOn(client.code, "tree").mockImplementation(async (_org, _repo, sha, path) => {
		const names = trees[sha]?.[path];
		if (!names) throw new ApiError(404, null, "Not found", "GET", path);
		return { path, ref: sha, sha, entries: names.map(name => ({
			name, sha, size: 0, mode: "", type: name.endsWith(".md") ? "blob" : "tree",
		})) };
	});
	const blob = vi.spyOn(client.code, "blob").mockImplementation(async (_org, _repo, sha, path) => {
		const text = contents[sha + ":" + path];
		if (text == null) throw new ApiError(404, null, "Not found", "GET", path);
		return { path, ref: sha, sha, name: path, size: text.length, contents: text };
	});
	const w = mount(UiRenderer, {
		props: { doc: { v: 2, root: node }, ctx: fakeContext({ repo: "api", ...ctx }) },
		global: { plugins: [r] },
	});
	await vi.dynamicImportSettled();
	await flushPromises();
	return { w, r, tree, blob, branches };
}

test("lists changes proposed on open branches and reads them at the branch tip", async () => {
	const { w, r, blob, branches } = await openInFlight();
	expect(branches).toHaveBeenCalledTimes(1);
	const items = w.findAll("aside nav a");
	expect(items.map(a => a.text())).toEqual(["improve search1/3", "add searchProposed on add-search2/2"]);
	expect(items[0]!.find("[aria-label]").attributes("aria-label")).toBe("1 of 3 tasks done");
	expect(w.get("article progress").attributes("value")).toBe("1");
	await items[1]!.trigger("click");
	await flushPromises();
	expect(r.currentRoute.value.query).toMatchObject({ folder: "add-search", ref: "add-search" });
	expect(w.get("[data-testid=proposed-note]").text()).toContain("Proposed on add-search");
	expect(w.get("header").text()).toContain("add-search · feat1");
	expect(blob).toHaveBeenLastCalledWith("acme", "api", "feat1", "openspec/changes/add-search/proposal.md", expect.anything());
	expect(w.get("article a[href*=\"/-/blob/\"]").attributes("href")).toBe("/acme/api/-/blob/feat1/openspec/changes/add-search/proposal.md");
});

test("a shared ref only selects a proposal that the listing found", async () => {
	const { w } = await openInFlight("/?folder=add-search&ref=elsewhere");
	expect(w.text()).toContain("Folder unavailable");
});

test("the outline lists decisions across collections and opens at the heading", async () => {
	const { w, r } = await openInFlight();
	await w.findAll("header a").find(a => a.text() === "Decisions")!.trigger("click");
	await flushPromises();
	expect(w.findAll("section h2").map(h => h.text())).toEqual(["improve searchChanges", "2026-01-01 · oldArchive"]);
	expect(w.findAll("section li").map(li => li.text())).toEqual(["Use one index", "Keep it simple"]);
	await w.get("input").setValue("simple");
	expect(w.findAll("section li").map(li => li.text())).toEqual(["Keep it simple"]);
	await w.get("section li a").trigger("click");
	await flushPromises();
	expect(r.currentRoute.value.query).toMatchObject({
		collection: "openspec/changes/archive", folder: "2026-01-01-old", file: "design.md", heading: "Keep it simple",
	});
	expect(r.currentRoute.value.query.outline).toBeUndefined();
});

const withProposals: NodeOf<"markdownLibrary"> = {
	...inFlight,
	collections: inFlight.collections.map(c => c.branches ? { ...c, proposals: { tool: "proposals", entity: "pull" } } : c),
};

test("open pull requests say which changes are proposed, however many branches there are", async () => {
	const page = { id: "pull", route: ":number", title: "Pull request" };
	vi.spyOn(registry, "ensure").mockResolvedValue();
	vi.spyOn(registry, "get").mockReturnValue({ catalogue: "", rights: [], actions: [], commands: [], contributions: [
		{ extension: "x.pulls", extensionName: "Pull requests", id: "pull-page", slot: "repo.page", kind: "page", title: null,
			icon: null, right: "read", render: "pull", page },
	] });
	const tool = vi.fn(async () => ({ items: [{ id: "118", title: "Propose search", ref: "add-search", sha: "feat1" }] }));
	const { w, branches } = await openInFlight("/?folder=add-search&ref=add-search", withProposals, { tool: tool as never, repo: "api/-/p/web" });
	expect(tool).toHaveBeenCalledWith("proposals", {}, expect.anything());
	expect(branches).not.toHaveBeenCalled();
	expect(w.findAll("aside nav a").map(a => a.text())).toEqual(["improve search1/3", "add searchProposed in 1182/2"]);
	// The pull request is the repository's, also on a project's page.
	const link = w.get("[data-testid=proposed-note] a");
	expect(link.text()).toBe("Propose search (118)");
	expect(link.attributes("href")).toBe("/acme/api/-/x/x.pulls/118");
	await w.get("input").setValue("propose");
	expect(w.findAll("aside nav a")).toHaveLength(1);
});

test("without the tool that lists proposals the branches are read", async () => {
	const tool = vi.fn(async () => { throw new ApiError(404, null, "Not found", "POST", "tools/proposals"); });
	const { w, branches } = await openInFlight("/", withProposals, { tool: tool as never });
	expect(branches).toHaveBeenCalledTimes(1);
	expect(w.text()).toContain("Proposed on add-search");
});

test("a repository without documents lists the projects that have some", async () => {
	const project = (name: string, root: string, installed = false) => ({ name, root, sha: "main", installations: installed
		? [{ installation_id: name, extension_id: "x.test", version: "1.0.0", digest: "" }] : [] });
	vi.spyOn(client, "listProjects").mockResolvedValue([project("web", "projects/web"), project("api", "projects/api", true), project("docs", "docs")]);
	vi.spyOn(registry, "ensure").mockResolvedValue();
	trees.main!["projects/api/openspec"] = ["specs"];
	trees.main!["projects/web/openspec"] = ["changes"];
	const node = { ...inFlight, projects: "openspec", collections: inFlight.collections.map(c => ({ ...c, path: "nowhere/" + c.path })) };
	const { w } = await openInFlight("/", node);
	expect(w.findAll("[aria-label=Projects] a").map(a => [a.text(), a.attributes("href")])).toEqual([
		["api projects/api", "/acme/api/-/p/api/x/x.test"],
		["web projects/web", "/acme/api/-/tree/main/projects/web/openspec"],
	]);
});
