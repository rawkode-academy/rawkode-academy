import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, expect, test, vi } from "vitest";
import { ApiError } from "../../../lib/api.ts";
import { client } from "../../../lib/client.ts";
import type { NodeOf } from "../../../lib/tartan-ui.ts";
import UiRenderer from "../UiRenderer.vue";
import { resolveHref } from "../../../lib/contributions.ts";
import { fakeContext, router } from "./context.ts";

const log: NodeOf<"decisionLog"> = {
	t: "decisionLog",
	title: "Decisions",
	paths: ["docs/adr", "docs/decisions"],
	statuses: [
		{ value: "proposed", label: "Proposed", tone: "info" },
		{ value: "accepted", label: "Accepted", tone: "success" },
		{ value: "superseded", label: "Superseded", tone: "muted" },
	],
	requireOwner: true,
};

const files: Record<string, string> = {
	"0001-record-decisions.md": "---\nstatus: accepted\ndate: 2025-01-02\ndecision-makers: [Ada]\n---\n# Record decisions\n\nWe keep ADRs.",
	"0002-use-sqlite.md": "# 2. Use SQLite\n\nDate: 2025-02-03\n\n## Status\n\nSuperseded by [3. Use Postgres](0003-use-postgres.md)\n",
	"0003-use-postgres.md": "---\nstatus: proposed\ndeciders: Grace, Linus\ntags: [storage]\n---\n# Use Postgres\n\n<script>bad()</script>Body text.",
	"README.md": "# Not a record",
};

afterEach(() => vi.restoreAllMocks());

let opened = 0;

async function open(selected?: string, { dir = "docs/decisions", empty = false } = {}) {
	vi.restoreAllMocks();
	// Each opening reads another commit, so no records are shared between them.
	const sha = `sha${++opened}`;
	const r = router();
	r.addRoute({ path: "/:org*/:repo/-/blob/:rest*", name: "code-blob", component: { template: "<div />" } });
	r.addRoute({ path: "/:org*/:repo/-/tree/:rest*", name: "code-tree", component: { template: "<div />" } });
	await r.push("/");
	vi.spyOn(client.code, "refs").mockResolvedValue({ head: empty ? null : { name: "main", sha } } as never);
	const tree = vi.spyOn(client.code, "tree").mockImplementation(async (_org, _repo, sha, path) => {
		if (path !== dir) throw new ApiError(404, null, "not found", "GET", path);
		return { path, ref: sha, sha, entries: Object.keys(files).map(name => ({ name, sha, size: 0, mode: "", type: "blob" })) } as never;
	});
	const blob = vi.spyOn(client.code, "blob").mockImplementation(async (_org, _repo, sha, path) => ({
		path, ref: sha, sha, name: path, size: 100, contents: files[path.split("/").pop()!] ?? null,
	}) as never);
	const w = mount(UiRenderer, {
		props: { doc: { v: 2, root: { ...log, selected } }, ctx: fakeContext({ base: "/acme/api/-/decisions", link: href => resolveHref(href, "/acme/api/-/decisions") }) },
		global: { plugins: [r] },
	});
	await vi.dynamicImportSettled();
	await flushPromises();
	return { w, tree, blob };
}

test("lists records with status, owner and date, from the first directory that exists", async () => {
	const { w, tree, blob } = await open();
	expect(tree).toHaveBeenCalledTimes(2);
	expect(blob).toHaveBeenCalledTimes(3);
	const rows = w.findAll("tbody tr").map(tr => tr.findAll("td").map(td => td.text()));
	expect(rows).toEqual([
		["ADR-0001", "Record decisions", "Accepted", "Ada", "2025-01-02"],
		["ADR-0002", "Use SQLite", "Superseded", "None", "2025-02-03"],
		["ADR-0003", "Use Postgresstorage", "Proposed", "Grace, Linus", ""],
	]);
	expect(w.findAll("tbody a").map(a => a.attributes("href"))).toEqual([
		"/acme/api/-/decisions/1", "/acme/api/-/decisions/2", "/acme/api/-/decisions/3",
	]);
	expect(w.text()).toContain("docs/decisions");
});

test("filters by status, missing owner and text", async () => {
	const { w } = await open();
	const button = (label: string) => w.findAll("button").find(b => b.text().startsWith(label))!;
	expect(button("No owner").text()).toBe("No owner 1");
	await button("No owner").trigger("click");
	expect(w.findAll("tbody a").map(a => a.text())).toEqual(["Use SQLite"]);
	await button("No owner").trigger("click");
	await button("Proposed").trigger("click");
	expect(w.findAll("tbody a").map(a => a.text())).toEqual(["Use Postgres"]);
	await button("All").trigger("click");
	await w.get("input").setValue("adr-1");
	expect(w.findAll("tbody a").map(a => a.text())).toEqual(["Record decisions"]);
	await w.get("input").setValue("grace");
	expect(w.findAll("tbody a").map(a => a.text())).toEqual(["Use Postgres"]);
});

test("a record shows its metadata, relations both ways and sanitized body", async () => {
	const { w } = await open("2");
	expect(w.text()).toContain("ADR-0002");
	expect(w.get("h2").text()).toBe("Use SQLite");
	expect(w.text()).toContain("Superseded by ADR-0003 Use Postgres.");
	expect(w.text()).toContain("This decision names no owner");
	expect(w.get("article a[href$='0002-use-sqlite.md']").attributes("href"))
		.toMatch(/^\/acme\/api\/-\/blob\/sha\d+\/docs\/decisions\/0002-use-sqlite\.md$/);

	const next = await open("0003-use-postgres");
	expect(next.w.find("script").exists()).toBe(false);
	expect(next.w.text()).toContain("Body text.");
	expect(next.w.get("section[aria-label='Related decisions']").text()).toContain("Supersedes");
	expect(next.w.get("section[aria-label='Related decisions']").text()).toContain("ADR-0002 Use SQLite");
	expect(next.w.text()).not.toContain("names no owner");
});

test("an unknown record and an empty repository say so", async () => {
	expect((await open("9")).w.text()).toContain("No decision record 9");
	const empty = await open(undefined, { empty: true });
	expect(empty.w.text()).toContain("No decision records on the default branch");
	expect(empty.tree).not.toHaveBeenCalled();
	const none = await open(undefined, { dir: "elsewhere" });
	expect(none.w.text()).toContain("Looked in docs/adr, docs/decisions");
});
