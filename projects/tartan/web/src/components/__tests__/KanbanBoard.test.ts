/**
 * The `board` node: the Kanban board the web draws for any extension. Moves show at once,
 * run the node's `onMove`, and are put back (and the board rendered again) when refused.
 */
import { flushPromises } from "@vue/test-utils";
import { describe, expect, test, vi } from "vitest";
import { ApiError } from "../../lib/api.ts";
import type { BoardNode } from "../../lib/tartan-ui.ts";
import { fakeContext, renderDoc } from "../ext/__tests__/context.ts";

const node = (): BoardNode => ({
	t: "board",
	columns: [
		{ id: "todo", title: "To do" },
		{ id: "doing", title: "In progress", tone: "info" },
		{ id: "done", title: "Done" },
	],
	lanes: [
		{ id: "p1", title: "P1 · urgent" },
		{ id: "~none", title: "None" },
	],
	cards: [
		{ id: "1", column: "todo", lane: "p1", group: "crates/gateway", title: "#1 Accept pushes", href: "../issues/1", badges: [{ text: "bug" }, { text: "Blocked", tone: "danger" }], payload: { number: 1 } },
		{ id: "2", column: "doing", lane: "~none", title: "#2 Board columns", payload: { number: 2 } },
	],
	onMove: { id: "move", payload: { board: "triage" } },
});

const cardIn = (w: ReturnType<typeof renderDoc>, title: string) =>
	w.findAll("[role=region] [aria-label]").find((cell) => cell.find(`article[aria-label^='${title}']`).exists())?.attributes("aria-label");

describe("drawing", () => {
	test("columns, lanes, groups, links and badges", () => {
		const w = renderDoc(node());
		const text = w.text();
		for (const title of ["To do", "In progress", "Done", "P1 · urgent", "None", "crates/gateway", "bug", "Blocked"]) {
			expect(text).toContain(title);
		}
		expect(w.find("article a").attributes("href")).toBe("/acme/api/issues/1");
		expect(cardIn(w, "#1")).toBe("To do, P1 · urgent");
	});

	test("a card's reference, state badge, property chips and entity link", () => {
		const w = renderDoc({
			...node(),
			defs: [{ name: "status", kind: "select", options: ["todo", "doing"], labels: { todo: "To do" } }],
			cards: [
				{
					id: "8",
					column: "done",
					title: "Ship the web interface",
					ref: "#8",
					entity: { kind: "issue", id: "8" },
					badges: [{ text: "closed", tone: "muted", icon: "issue-closed" }],
					properties: { status: "todo" },
				},
			],
		});
		const card = w.find("article");
		expect(card.attributes("aria-label")).toBe("#8 Ship the web interface");
		expect(card.text()).toContain("#8");
		expect(card.text()).toContain("closed");
		expect(card.find("a").attributes("href")).toBe("/acme/api/issues/8");
		expect(card.find("[data-hue]").text()).toBe("To do");
	});

	test("collapsing a lane hides its cells", async () => {
		const w = renderDoc(node());
		const before = w.findAll("article").length;
		await w.find("button[aria-expanded]").trigger("click");
		expect(w.find("button[aria-expanded]").attributes("aria-expanded")).toBe("false");
		expect(w.findAll("article").length).toBeLessThan(before);
	});

	test("without onMove, or the right to run it, cards stay put", () => {
		const w = renderDoc({ ...node(), onMove: undefined });
		expect(w.find("article").attributes("draggable")).toBe("false");
		expect(w.find("select[aria-label^='Move']").exists()).toBe(false);
		const r = renderDoc(node(), fakeContext({ may: () => false }));
		expect(r.find("select[aria-label^='Move']").exists()).toBe(false);
	});
});

describe("moving", () => {
	test("shows the move at once and runs onMove with the board's and the card's payload", async () => {
		let finish!: () => void;
		const ctx = fakeContext();
		ctx.run.mockImplementation(() => new Promise((resolve) => (finish = () => resolve({}))));
		const w = renderDoc(node(), ctx);
		await w.find("select[aria-label^='Move #1']").setValue("done");
		expect(cardIn(w, "#1")).toBe("Done, P1 · urgent");
		expect(w.find("article[aria-label^='#1']").attributes("aria-busy")).toBe("true");
		expect(ctx.run).toHaveBeenCalledWith(expect.objectContaining({ id: "move" }), {
			board: "triage",
			number: 1,
			column: "done",
		});
		finish();
		await flushPromises();
		expect(w.find("article[aria-label^='#1']").attributes("aria-busy")).toBe("false");
		expect(ctx.rerender).not.toHaveBeenCalled();
	});

	test.each([
		["a refusal", new ApiError(400, { error: "no" }, "no", "POST", "/x")],
		["a conflict", new ApiError(409, { error: "changed", kind: "conflict" }, "changed", "POST", "/x")],
	])("puts the card back after %s and renders the board again", async (_name, error) => {
		const ctx = fakeContext();
		ctx.run.mockRejectedValue(error);
		const w = renderDoc(node(), ctx);
		await w.find("select[aria-label^='Move #1']").setValue("done");
		await flushPromises();
		expect(cardIn(w, "#1")).toBe("To do, P1 · urgent");
		expect(ctx.rerender).toHaveBeenCalledOnce();
	});

	test("holds background refreshes while a move is in flight", async () => {
		const release = vi.fn();
		const hold = vi.fn(() => release);
		const ctx = fakeContext({ hold });
		const w = renderDoc(node(), ctx);
		await w.find("select[aria-label^='Move #2']").setValue("todo");
		expect(hold).toHaveBeenCalledOnce();
		await flushPromises();
		expect(release).toHaveBeenCalledOnce();
	});
});
