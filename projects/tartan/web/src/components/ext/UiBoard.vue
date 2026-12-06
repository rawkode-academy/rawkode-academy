<script setup lang="ts">
/**
 * A `board` node: the forge's Kanban board. Moving a card (by drag and drop, or its "Move to…"
 * picker) shows at once and runs `onMove` with `{…onMove.payload, …card.payload, column}`
 * (and `lane` when lanes move; design D5). A refused move (a conflict included) puts the card
 * back and renders the contribution again. Background refreshes wait while a card is dragged
 * or a move is in flight. Without `onMove` (or the right to run it), the board is read only.
 */
import { reactive, shallowRef, watch } from "vue";
import { columnOf, moveCard, movePayload } from "../../lib/kanban.ts";
import type { BoardNode, NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import KanbanBoard from "../kanban/KanbanBoard.vue";

const props = defineProps<{ node: NodeOf<"board"> }>();
const context = useUiContext();

/** What the board shows: the node, with moves in flight applied. */
const shown = shallowRef<BoardNode>(props.node);
const pending = reactive(new Set<string>());
watch(() => props.node, (node) => {
	if (pending.size === 0) shown.value = node;
});

const readonly = () => !props.node.onMove || !context.may(props.node.onMove.id);

let releaseDrag: (() => void) | undefined;
const dragging = (active: boolean) => {
	if (active) releaseDrag ??= context.hold();
	else {
		releaseDrag?.();
		releaseDrag = undefined;
	}
};

const move = async (id: string, column: string, lane: string | null) => {
	const action = props.node.onMove;
	const before = shown.value;
	const card = before.cards.find((c) => c.id === id);
	if (!action || !card || pending.has(id)) return;
	if (columnOf(before, id) === column && !(before.moveLanes && lane !== null)) return;
	const optimistic = moveCard(before, id, column, lane);
	shown.value = optimistic;
	pending.add(id);
	const release = context.hold();
	try {
		await context.run(action, movePayload(before, card, column, lane));
	} catch {
		// Put the card back, unless something newer replaced the board meanwhile, and ask
		// for the board as it is now (a conflict means it changed).
		if (shown.value === optimistic) shown.value = before;
		context.rerender({});
	} finally {
		pending.delete(id);
		release();
		if (pending.size === 0 && props.node !== before) shown.value = props.node;
	}
};
</script>

<template>
	<KanbanBoard :board="shown" :pending="pending" :readonly="readonly()" @move="move" @dragging="dragging" />
</template>
