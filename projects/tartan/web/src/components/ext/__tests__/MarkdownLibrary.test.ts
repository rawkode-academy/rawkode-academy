import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, expect, test, vi } from "vitest";
import { client } from "../../../lib/client.ts";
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
