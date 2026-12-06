import { describe, expect, test } from "vitest";
import { cellGroups, columnCount, columnOf, laneCount, laneOf, moveCard, movePayload } from "./kanban.ts";
import type { BoardNode } from "./tartan-ui.ts";

const board = (moveLanes = false): BoardNode => ({
	t: "board",
	columns: [
		{ id: "todo", title: "To do" },
		{ id: "done", title: "Done" },
	],
	lanes: [
		{ id: "bug", title: "bug" },
		{ id: "docs", title: "docs" },
	],
	cards: [
		// A multi-select puts card 1 in both lanes.
		{ id: "1", column: "todo", lane: "bug", group: "web", title: "#1 One", payload: { number: 1 } },
		{ id: "1", column: "todo", lane: "docs", title: "#1 One", payload: { number: 1 } },
		{ id: "2", column: "done", lane: "docs", title: "#2 Two", payload: { number: 2 } },
		{ id: "3", column: "todo", lane: "nowhere", title: "#3 Three" },
	],
	onMove: { id: "move", payload: { board: "triage" } },
	moveLanes,
});

describe("cells", () => {
	test("a card naming no known lane goes to the first", () => {
		const b = board();
		expect(laneOf(b, b.cards[3]!)).toBe("bug");
		expect(laneOf({ ...b, lanes: [] }, b.cards[0]!)).toBeNull();
	});

	test("groups a cell's cards in the node's order", () => {
		expect(cellGroups(board(), "bug", "todo")).toEqual([
			{ group: "web", cards: [expect.objectContaining({ id: "1" })] },
			{ group: null, cards: [expect.objectContaining({ id: "3" })] },
		]);
	});

	test("counts each card once", () => {
		expect(columnCount(board(), "todo")).toBe(2);
		expect(laneCount(board(), "docs")).toBe(2);
		expect(columnOf(board(), "2")).toBe("done");
		expect(columnOf(board(), "9")).toBeNull();
	});
});

describe("moveCard", () => {
	test("moves a multi-lane card in every lane it is in", () => {
		const moved = moveCard(board(), "1", "done");
		expect(moved.cards.filter((c) => c.id === "1").map((c) => [c.lane, c.column])).toEqual([
			["bug", "done"],
			["docs", "done"],
		]);
	});

	test("moves between lanes when the board says lanes move, keeping one copy", () => {
		const moved = moveCard(board(true), "1", "done", "docs");
		expect(moved.cards.filter((c) => c.id === "1").map((c) => [c.lane, c.column])).toEqual([["docs", "done"]]);
		// Without moveLanes the lane is ignored.
		expect(moveCard(board(), "2", "todo", "bug").cards[2]).toMatchObject({ lane: "docs", column: "todo" });
	});

	test("leaves the original node untouched", () => {
		const before = board();
		const snapshot = structuredClone(before);
		moveCard(before, "2", "todo");
		expect(before).toEqual(snapshot);
	});

	test("ignores unknown columns and cards", () => {
		const b = board();
		expect(moveCard(b, "1", "nope")).toBe(b);
		expect(moveCard(b, "9", "done")).toBe(b);
	});
});

test("a move posts the board's payload, the card's and the column (D5)", () => {
	const b = board();
	expect(movePayload(b, b.cards[2]!, "todo")).toEqual({ board: "triage", number: 2, column: "todo" });
	expect(movePayload(b, b.cards[2]!, "todo", "bug")).toEqual({ board: "triage", number: 2, column: "todo" });
	const laned = board(true);
	expect(movePayload(laned, laned.cards[2]!, "todo", "bug")).toEqual({
		board: "triage",
		number: 2,
		column: "todo",
		lane: "bug",
	});
});
