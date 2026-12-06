/**
 * The generic renderer: every tartan-ui@2 node type has a TypeScript type and a renderer
 * (checked against the schema itself), each renders, and the interactive ones talk to the
 * host only through the context: actions, re-renders and read tools.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { flushPromises } from "@vue/test-utils";
import { describe, expect, test } from "vitest";
import { NODE_TYPES, type NodeType, TONES, type UiNode } from "../../../lib/tartan-ui.ts";
import { renderers } from "../nodes.ts";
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
	board: [{ t: "board", columns: [{ id: "todo", title: "To do" }], cards: [{ id: "1", column: "todo", title: "#1 Card" }] }, "#1 Card"],
	propertyEditor: [{ t: "propertyEditor", defs: [{ name: "priority", kind: "select", label: "Priority", options: ["p1"] }], values: { priority: "p1" } }, "Priority"],
	markdownEditor: [{ t: "markdownEditor", name: "body", label: "Description", value: "Some *text*" }, "Description"],
	diff: [{ t: "diff", ref: "main", annotations: [{ path: "a.rs", line: 3, text: "here" }] }, "here"],
	query: [{ t: "query", tool: "list", items: "issues", columns: [{ key: "title", title: "Title" }] }, "Title"],
	timeline: [{ t: "timeline", items: [{ time: 0, text: "opened" }] }, "opened"],
	filterBar: [{ t: "filterBar", filters: [{ name: "state", label: "State", kind: "select", options: [{ value: "open", label: "Open" }], value: "open" }] }, "Open"],
};

describe("each node type renders", () => {
	test.each(NODE_TYPES)("%s", async (t) => {
		const [node, shows] = samples[t];
		const w = renderDoc(node, fakeContext({ tool: (async () => ({ issues: [{ title: "Row" }] })) as never }));
		await flushPromises();
		expect(w.html().length).toBeGreaterThan(0);
		if (shows) expect(w.text()).toContain(shows);
	});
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
		await t.find("button").trigger("click");
		expect(ctx.rerender).toHaveBeenLastCalledWith({ state: true });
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
