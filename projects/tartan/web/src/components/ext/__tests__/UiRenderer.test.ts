/**
 * The generic renderer: every tartan-ui@2 node type has a TypeScript type and a renderer
 * (checked against the schema itself), each renders, and the interactive ones talk to the
 * host only through the context: actions, re-renders and read tools.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { flushPromises } from "@vue/test-utils";
import { describe, expect, test, vi } from "vitest";
import { NODE_TYPES, type NodeType, TONES, type UiNode } from "../../../lib/tartan-ui.ts";
import { renderers } from "../nodes.ts";
import { client } from "../../../lib/client.ts";
import { fakeContext, renderDoc } from "./context.ts";

const schema = JSON.parse(
	readFileSync(resolve(process.cwd(), "../sdk/tartan-ui.schema.json"), "utf8"),
) as { $defs: Record<string, { oneOf?: { $ref: string }[]; enum?: string[] }> };

test("every schema node type has a type and a renderer, and nothing else does", () => {
	const fromSchema = schema.$defs.node!.oneOf!.map((r) => r.$ref.replace("#/$defs/", "")).sort();
	expect([...NODE_TYPES].sort()).toEqual(fromSchema);
	expect(Object.keys(renderers()).sort()).toEqual(fromSchema);
	for (const t of NODE_TYPES) expect(renderers()[t], t).toBeDefined();
	expect([...TONES]).toEqual(schema.$defs.tone!.enum);
});

const text = (t: string): UiNode => ({ t: "text", text: t });
const action = { id: "save", payload: { number: 1 } };

/** One node of each type, and text each shows. */
const samples: Record<NodeType, [UiNode, string]> = {
	stack: [{ t: "stack", children: [text("in a stack")] }, "in a stack"],
	row: [{ t: "row", children: [text("in a row")], align: "between" }, "in a row"],
	grid: [{ t: "grid", cols: 3, children: [text("in a grid")] }, "in a grid"],
	card: [{ t: "card", title: "A card", children: [text("body")] }, "A card"],
	section: [{ t: "section", title: "New issue", children: [text("x")] }, "New issue"],
	divider: [{ t: "divider" }, ""],
	heading: [{ t: "heading", text: "Title", level: 3 }, "Title"],
	text: [{ t: "text", text: "plain", tone: "danger", mono: true }, "plain"],
	label: [{ t: "label", text: "a label" }, "a label"],
	badge: [{ t: "badge", text: "open", tone: "success" }, "open"],
	empty: [{ t: "empty", text: "Nothing here", body: "Yet" }, "Nothing here"],
	markdown: [{ t: "markdown", md: "**bold**" }, "bold"],
	code: [{ t: "code", text: "cue export", lang: "shell" }, "cue export"],
	link: [{ t: "link", text: "Open", href: "7" }, "Open"],
	person: [{ t: "person", account: "a1" }, ""],
	stat: [{ t: "stat", label: "Open", value: 1200 }, "Open"],
	kv: [{ t: "kv", items: [{ k: "State", v: "open" }, { k: "Count", v: 3 }, { k: "None", v: null }] }, "State"],
	alert: [{ t: "alert", tone: "warning", title: "Careful", body: text("detail") }, "Careful"],
	table: [{ t: "table", columns: ["A", "B"], rows: [["one", 2]] }, "one"],
	list: [{ t: "list", items: [text("first")] }, "first"],
	button: [{ t: "button", text: "Ping", action }, "Ping"],
	form: [{ t: "form", fields: [{ t: "input", name: "title", label: "Title" }], submit: { text: "Open issue", action } }, "Open issue"],
	input: [{ t: "input", name: "q", label: "Query" }, "Query"],
	textarea: [{ t: "textarea", name: "body", label: "Body" }, "Body"],
	select: [{ t: "select", name: "s", label: "Pick", options: [{ value: "a", label: "Ay" }] }, "Pick"],
	checkbox: [{ t: "checkbox", name: "c", label: "Check" }, "Check"],
	markdownLibrary: [{ t: "markdownLibrary", title: "Docs", collections: [{ label: "Guides", path: "docs", index: "intro.md" }] }, "Docs"],
	board: [{ t: "board", columns: [{ id: "todo", title: "To do" }], cards: [{ id: "1", column: "todo", title: "#1 Card" }] }, "#1 Card"],
	propertyEditor: [{ t: "propertyEditor", defs: [{ name: "priority", kind: "select", label: "Priority", options: ["p1"] }], values: { priority: "p1" } }, "Priority"],
	markdownEditor: [{ t: "markdownEditor", name: "body", label: "Description", value: "Some *text*" }, "Some text"],
	diff: [{ t: "diff", ref: "main", annotations: [{ path: "a.rs", line: 3, text: "here" }] }, "here"],
	query: [{ t: "query", tool: "list", items: "issues", columns: [{ key: "title", title: "Title" }] }, "Title"],
	timeline: [{ t: "timeline", items: [{ time: 0, text: "opened" }] }, "opened"],
	filterBar: [{ t: "filterBar", filters: [{ name: "state", label: "State", kind: "select", options: [{ value: "open", label: "Open" }], value: "open" }] }, "Open"],
	nav: [{ t: "nav", label: "Boards", items: [{ text: "Triage", href: "triage", icon: "project", current: true }, { text: "Gateway", href: "gateway", note: "crates/gateway" }] }, "Gateway"],
	split: [{ t: "split", main: [text("the content")], aside: [text("the aside")] }, "the aside"],
	compose: [{ t: "compose", title: { name: "_title", placeholder: "Issue title" }, body: { name: "_body" }, submit: { text: "Create issue", action } }, "Create issue"],
	accessChanges: [{ t: "accessChanges", ref: "h2", base: "b1" }, ""],
	specReview: [{ t: "specReview", tool: "review", args: { number: 1 } }, ""],
	reviewDraft: [{ t: "reviewDraft", id: "1", sha: "h1", comment: action, decide: action }, "Approve"],
	decisionLog: [{ t: "decisionLog", title: "Decisions", paths: ["docs/adr"], statuses: [{ value: "accepted", label: "Accepted", tone: "success" }] }, "Decisions"],
};

describe("each node type renders", () => {
	test.each(NODE_TYPES)("%s", async (t) => {
		const [node, shows] = samples[t];
		const w = renderDoc(node, fakeContext({ tool: (async () => ({ issues: [{ title: "Row" }] })) as never }));
		await flushPromises();
		if (["diff", "markdownLibrary", "decisionLog", "specReview", "reviewDraft"].includes(t)) await vi.dynamicImportSettled();
		// Access changes show nothing to somebody who is not signed in.
		if (t !== "accessChanges") expect(w.html().length).toBeGreaterThan(0);
		if (shows) expect(w.text()).toContain(shows);
	});
});

test("a diff with a base shows what the ref adds to it", async () => {
	const commit = (sha: string, parent: string) => ({ sha, parents: [parent], subject: `commit ${sha}` });
	const files: Record<string, string> = { m0: "one\n", h2: "one\ntwo\n" };
	const code = {
		commit: async (_o: string, _r: string, sha: string) => ({ commit: commit(sha === "h1" ? "h1" : "h2", sha === "h1" ? "m0" : "h1"), stats: [{ path: "a.txt" }], patch: "" }),
		commits: async (_o: string, _r: string, { ref }: { ref: string }) => ({
			commits: ref === "h2" ? [commit("h2", "h1"), commit("h1", "m0"), commit("m0", "")] : [commit("b1", "m0"), commit("m0", "")],
		}),
		blob: async (_o: string, _r: string, sha: string) => ({ contents: files[sha] }),
	};
	const spies = Object.entries(code).map(([name, read]) => vi.spyOn(client.code, name as "commit").mockImplementation(read as never));
	const w = renderDoc({ t: "diff", ref: "h2", base: "b1" });
	await vi.dynamicImportSettled();
	await vi.waitFor(() => expect(w.findAll("li").map((li) => li.text())).toEqual([expect.stringContaining("commit h2"), expect.stringContaining("commit h1")]));
	expect(w.text()).not.toContain("No lines changed");
	for (const spy of spies) spy.mockRestore();
});

test("access changes say who gets and who loses what", async () => {
	const { account } = await import("../../../lib/account.ts");
	const before = account.me;
	account.me = { anonymous: false } as never;
	const commit = (sha: string) => ({ sha, parents: [], subject: sha });
	const spies = [
		vi.spyOn(client.code, "commits").mockImplementation((async (_o: string, _r: string, { ref }: { ref: string }) => ({
			commits: ref === "h2" ? [commit("h2"), commit("m0")] : [commit("b1"), commit("m0")],
		})) as never),
		vi.spyOn(client, "accessChanges").mockResolvedValue({
			valid: true,
			changes: [
				{ name: "alice", identity: "x:sub:1", gains: ["branches.push"], loses: [] },
				{ name: "bob", identity: "x:sub:2", gains: [], loses: ["*"] },
			],
		}),
	];
	const w = renderDoc({ t: "accessChanges", ref: "h2", base: "b1" });
	await vi.dynamicImportSettled();
	await vi.waitFor(() => expect(w.text()).toContain("alice gets branches.push"));
	expect(w.text()).toContain("bob loses every permission");
	// Compared with where the branch started, not with what landed since.
	expect(client.accessChanges).toHaveBeenCalledWith("acme", "api", "m0", "h2", expect.anything());
	for (const spy of spies) spy.mockRestore();
	account.me = before;
});

describe("display", () => {
	test("markdown goes through the sanitiser", () => {
		// Under happy-dom DOMPurify removes elements but keeps attributes (event handlers and
		// `javascript:` URLs), so only elements are checked here; in a browser it strips both.
		const w = renderDoc({ t: "markdown", md: "<script>alert(1)</script>\n\n[x](javascript:alert(1)) **bold**" });
		expect(w.html()).not.toContain("<script");
		expect(w.find("strong").text()).toBe("bold");
	});

	test("links: relative ones resolve against the base page, unsafe ones are not links", () => {
		const w = renderDoc({
			t: "stack",
			children: [
				{ t: "link", text: "rel", href: "7" },
				{ t: "link", text: "out", href: "https://example.com" },
				{ t: "link", text: "bad", href: "javascript:alert(1)" },
			],
		});
		const anchors = w.findAll("a");
		expect(anchors.map((a) => a.attributes("href"))).toEqual(["/acme/api/test/7", "https://example.com"]);
		expect(anchors[1]!.attributes("rel")).toContain("noopener");
		expect(w.text()).toContain("bad");
	});

	test("a heading's subtitle, a link button and a nav's current link", () => {
		const w = renderDoc({
			t: "stack",
			children: [
				{ t: "heading", text: "Triage", subtitle: "Lanes by priority" },
				{ t: "link", text: "New issue", href: "new", icon: "plus", variant: "primary" },
				samples.nav[0],
			],
		});
		expect(w.find("h2").text()).toBe("Triage");
		expect(w.text()).toContain("Lanes by priority");
		const anchors = w.findAll("a");
		expect(anchors.map((a) => a.attributes("href"))).toEqual(["/acme/api/test/new", "/acme/api/test/triage", "/acme/api/test/gateway"]);
		expect(anchors[0]!.find("svg").exists()).toBe(true);
		expect(anchors[1]!.attributes("aria-current")).toBe("page");
		expect(anchors[2]!.attributes("aria-current")).toBeUndefined();
		expect(anchors[2]!.text()).toContain("crates/gateway");
	});

	test("a list query shows typed cells: state icon, title and id, time, person, badge and coloured chips", async () => {
		const tool = async () => ({
			issues: [
				{
					number: 7,
					title: "Archive the old boards",
					state: "open",
					updatedAt: Date.now() - 60_000,
					author: { kind: "agent", id: "acct_bot", onBehalfOf: "did:plc:alice" },
					project: "web",
					properties: { tags: ["bug", "infra"], estimate: 3, notes: "long" },
				},
			],
			properties: [
				{ name: "tags", kind: "multiselect", options: ["bug", "infra"], colors: { bug: "madder" } },
				{ name: "estimate", kind: "number", label: "Estimate" },
				{ name: "notes", kind: "longtext" },
			],
		});
		const w = renderDoc(
			{
				t: "query",
				tool: "list",
				items: "issues",
				layout: "list",
				rowHref: "{number}",
				columns: [
					{ key: "state", title: "State", kind: "icon", tones: { open: "success" }, icons: { open: "issue-opened" } },
					{ key: "title", title: "Title" },
					{ key: "number", title: "Number", kind: "id" },
					{ key: "updatedAt", title: "Updated", kind: "date" },
					{ key: "author", title: "Author", kind: "person", prefix: "by" },
					{ key: "project", title: "Project", kind: "badge" },
					{ key: "properties", title: "Properties", kind: "chips", defs: "properties" },
				],
			},
			fakeContext({ tool: tool as never }),
		);
		await flushPromises();
		expect(w.find("table").exists()).toBe(false);
		const row = w.find("li");
		expect(row.find("a").attributes("href")).toBe("/acme/api/test/7");
		expect(row.find("a").text()).toBe("Archive the old boards");
		expect(row.text()).toContain("#7");
		expect(row.find("svg[aria-label=open]").exists()).toBe(true);
		expect(row.find("time").text()).toMatch(/ago|now/);
		expect(row.text()).toContain("by");
		expect(row.text()).toContain("web");
		const chips = row.findAll("[data-hue]");
		expect(chips.map((c) => c.text())).toEqual(["bug", "infra", "Estimate: 3"]);
		expect(chips[0]!.attributes("data-hue")).toBe("madder");
		expect(chips[2]!.attributes("data-hue")).toBe("neutral");
	});

	test.each(["list", "table"] as const)("a %s query shows an author who isn't a person by its name", async (layout) => {
		const author = { kind: "ext", id: "cuenv-build.tartan.rawkode.academy", name: "Cuenv Build" };
		const tool = async () => ({ issues: [{ number: 8, title: "nightly keeps failing", author }] });
		const columns = [
			{ key: "title", title: "Title" },
			{ key: "author", title: "Author", kind: "person" as const },
		];
		const w = renderDoc({ t: "query", tool: "list", items: "issues", layout, columns }, fakeContext({ tool: tool as never }));
		await flushPromises();
		expect(w.text()).toContain("Cuenv Build");
		expect(w.text()).not.toContain(author.id);
	});

	test("a button the caller may not run is hidden", () => {
		const w = renderDoc({ t: "button", text: "Ping", action }, fakeContext({ may: () => false }));
		expect(w.find("button").exists()).toBe(false);
	});
});

describe("interaction", () => {
	test("a button runs its action with its payload", async () => {
		const ctx = fakeContext();
		const w = renderDoc({ t: "button", text: "Ping", action }, ctx);
		await w.find("button").trigger("click");
		expect(ctx.run).toHaveBeenCalledWith(action, { number: 1 });
	});

	test("an account field resolves a linked person and never submits a failed lookup as an unassigned request", async () => {
		const id = "acct_01jdzx3v6q8k9m2n4p5r7s8t9w";
		const found = { did: "did:web:example.com", handle: "example.com" };
		const lookup = vi.spyOn(client, "resolveHandle")
			.mockResolvedValueOnce({ ...found, account: null })
			.mockResolvedValueOnce({ ...found, account: id });
		const ctx = fakeContext();
		const w = renderDoc({
			t: "form", fields: [{ t: "input", inputType: "account", name: "reviewer" }],
			submit: { text: "Ask", action: { id: "request" } },
		}, ctx);
		try {
			await w.get("input[name=reviewer]").setValue("@Example.com");
			await w.get("form").trigger("submit");
			await flushPromises();
			expect(lookup).toHaveBeenCalledWith("example.com");
			expect(ctx.run).not.toHaveBeenCalled();
			expect(w.get("[role=alert]").text()).toContain("linked forge account");
			await w.get("form").trigger("submit");
			await flushPromises();
			expect(ctx.run).toHaveBeenCalledWith({ id: "request" }, { reviewer: id });
		} finally {
			lookup.mockRestore();
			w.unmount();
		}
	});

	test("a form submits its fields' values with the action's payload", async () => {
		const ctx = fakeContext();
		const w = renderDoc(
			{
				t: "form",
				fields: [
					{ t: "input", name: "_title", label: "Title", value: "" },
					{ t: "select", name: "priority", label: "Priority", options: [{ value: "p1", label: "P1" }, { value: "p2", label: "P2" }], value: "p2" },
					{ t: "checkbox", name: "blocked", label: "Blocked" },
				],
				submit: { text: "Open issue", action: { id: "create", payload: { from: "tab" } } },
			},
			ctx,
		);
		await w.find("input[name=_title]").setValue("Typed");
		await w.find("form").trigger("submit");
		await flushPromises();
		expect(ctx.run).toHaveBeenCalledWith(expect.objectContaining({ id: "create" }), {
			_title: "Typed",
			priority: "p2",
			blocked: false,
			from: "tab",
		});
	});

	test("a filter bar renders the contribution again with the filter's value", async () => {
		const ctx = fakeContext();
		const w = renderDoc(samples.filterBar[0], ctx);
		const closed = { t: "filterBar", filters: [{ name: "state", kind: "toggle", label: "Mine", value: false }] } as UiNode;
		await w.findAll("button").at(0)!.trigger("click");
		expect(ctx.rerender).toHaveBeenCalledWith({ state: "open" });
		const t = renderDoc(closed, ctx);
		await t.get('input[type="checkbox"]').trigger("click");
		await flushPromises();
		expect(ctx.rerender).toHaveBeenLastCalledWith({ state: true });
	});

	test("a filter bar shows counts, a placeholder choice, a refresh and its end nodes; text applies as typed", async () => {
		vi.useFakeTimers();
		try {
			const ctx = fakeContext();
			const w = renderDoc(
				{
					t: "filterBar",
					refresh: true,
					filters: [
						{ name: "state", kind: "select", variant: "segmented", value: "open", options: [{ value: "open", label: "Open", count: 7 }, { value: "all", label: "All", count: 8 }] },
						{ name: "q", kind: "text", placeholder: "Search titles or #number" },
						{ name: "project", kind: "select", variant: "dropdown", placeholder: "All projects", options: [{ value: "web" }] },
					],
					end: [{ t: "link", text: "New issue", href: "new", variant: "primary" }],
				},
				ctx,
			);
			expect(w.find("[role=group]").text()).toMatch(/Open\s*7\s*All\s*8/);
			expect(w.find("input").attributes("placeholder")).toBe("Search titles or #number");
			expect(w.findAll("option").map((o) => o.text())).toEqual(["All projects", "web"]);
			expect(w.find("a").text()).toContain("New issue");
			await w.find("input").setValue("push");
			expect(ctx.rerender).not.toHaveBeenCalled();
			vi.advanceTimersByTime(300);
			expect(ctx.rerender).toHaveBeenCalledWith({ q: "push" });
			await w.find("select").setValue("web");
			expect(ctx.rerender).toHaveBeenLastCalledWith({ project: "web" });
			await w.find("button[aria-label=Refresh]").trigger("click");
			expect(ctx.rerender).toHaveBeenLastCalledWith({});
		} finally {
			vi.useRealTimers();
		}
	});

	test("a query pages through its read tool", async () => {
		const calls: Record<string, unknown>[] = [];
		const tool = async (_name: string, args: Record<string, unknown>) => {
			calls.push(args);
			return args.cursor ? { issues: [{ n: 2, title: "Second" }], next: null } : { issues: [{ n: 1, title: "First" }], next: "c2" };
		};
		const w = renderDoc(
			{
				t: "query",
				tool: "list",
				args: { state: "open" },
				items: "issues",
				columns: [{ key: "title", title: "Title" }],
				rowHref: "{n}",
				paginate: { param: "cursor", next: "next" },
			},
			fakeContext({ tool: tool as never }),
		);
		await flushPromises();
		expect(w.findAll("tbody tr")).toHaveLength(1);
		expect(w.find("tbody a").attributes("href")).toBe("/acme/api/test/1");
		await w.findAll("button").find((b) => b.text() === "Load more")!.trigger("click");
		await flushPromises();
		expect(calls).toEqual([{ state: "open" }, { state: "open", cursor: "c2" }]);
		expect(w.text()).toContain("Second");
		expect(w.findAll("button").some((b) => b.text() === "Load more")).toBe(false);
	});

	test("a markdown editor saves its text under its name", async () => {
		const ctx = fakeContext();
		const w = renderDoc({ t: "markdownEditor", name: "body", label: "Description", value: "Old", onSave: action }, ctx);
		await w.findAll("button").find((b) => b.text() === "Edit")!.trigger("click");
		await w.find("textarea").setValue("New");
		await w.findAll("button").find((b) => b.text().startsWith("Save"))!.trigger("click");
		await flushPromises();
		expect(ctx.run).toHaveBeenCalledWith(action, { number: 1, body: "New" });
	});

	test("a property editor is read only without onChange", () => {
		const w = renderDoc(samples.propertyEditor[0]);
		expect(w.find("[data-read-only-properties]").exists()).toBe(true);
		const e = renderDoc({ ...(samples.propertyEditor[0] as object), onChange: action } as unknown as UiNode);
		expect(e.find("[data-read-only-properties]").exists()).toBe(false);
		expect(e.find("select").exists()).toBe(true);
	});
});
