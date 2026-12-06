/**
 * Pure helpers over a `board` node (tartan-ui@2): the cards of a cell grouped as the node
 * orders them, counts, and moving a card between columns (and lanes) locally, so a drag shows
 * at once while its `onMove` action is in flight. The next render replaces whatever these guessed.
 */

import type { BoardCard, BoardNode } from "./tartan-ui.ts";

/** The lane id a card belongs to on a board with lanes; cards that name none go to the first lane. */
export const laneOf = (board: BoardNode, card: BoardCard): string | null => {
	const lanes = board.lanes ?? [];
	if (lanes.length === 0) return null;
	return lanes.some((l) => l.id === card.lane) ? card.lane! : lanes[0]!.id;
};

/** A cell's cards in groups, in the order the node lists them; a card without a group is in the `null` group. */
export const cellGroups = (
	board: BoardNode,
	lane: string | null,
	column: string,
): { group: string | null; cards: BoardCard[] }[] => {
	const groups = new Map<string | null, BoardCard[]>();
	for (const card of board.cards) {
		if (card.column !== column || laneOf(board, card) !== lane) continue;
		const key = card.group ?? null;
		groups.set(key, [...(groups.get(key) ?? []), card]);
	}
	return [...groups].map(([group, cards]) => ({ group, cards }));
};

/** How many cards a column holds across lanes, each card once. */
export const columnCount = (board: BoardNode, column: string): number =>
	new Set(board.cards.filter((c) => c.column === column).map((c) => c.id)).size;

/** How many cards a lane holds, each card once. */
export const laneCount = (board: BoardNode, lane: string | null): number =>
	new Set(board.cards.filter((c) => laneOf(board, c) === lane).map((c) => c.id)).size;

/** The column a card is in, or null when it is not on the board. */
export const columnOf = (board: BoardNode, id: string): string | null =>
	board.cards.find((c) => c.id === id)?.column ?? null;

/**
 * The board with a card moved to `column` (and, on a board whose cards move between lanes,
 * to `lane`). A card shown in several lanes (a multi-select) moves in each. Returns the node
 * unchanged when the card or column does not exist.
 */
export const moveCard = (board: BoardNode, id: string, column: string, lane?: string | null): BoardNode => {
	if (!board.columns.some((c) => c.id === column)) return board;
	if (!board.cards.some((c) => c.id === id)) return board;
	const toLane = board.moveLanes && lane !== undefined && lane !== null ? lane : undefined;
	const seen = new Set<string>();
	const cards = board.cards
		.map((card) => (card.id === id ? { ...card, column, ...(toLane !== undefined ? { lane: toLane } : {}) } : card))
		// Moving to a lane may put two copies of a card in the same place: keep one.
		.filter((card) => {
			if (card.id !== id) return true;
			const key = `${card.lane ?? ""}\u0000${card.column}`;
			if (seen.has(key)) return false;
			seen.add(key);
			return true;
		});
	return { ...board, cards };
};

/** The payload a move posts (design D5): `{…onMove.payload, …card.payload, column}`, and `lane` when lanes move. */
export const movePayload = (
	board: BoardNode,
	card: BoardCard,
	column: string,
	lane?: string | null,
): Record<string, unknown> => ({
	...board.onMove?.payload,
	...card.payload,
	column,
	...(board.moveLanes && lane !== undefined && lane !== null ? { lane } : {}),
});
