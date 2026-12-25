<script setup lang="ts">
/**
 * A `board` node: lanes as rows, columns across, and headed groups inside each cell. Cards
 * move by drag and drop, or by their column picker; either way the parent runs the move. A
 * read-only board offers neither.
 */
import { computed, reactive, ref } from "vue";
import { css } from "styled-system/css";
import { optionHue } from "../../lib/hue.ts";
import { cellGroups, columnCount, laneCount } from "../../lib/kanban.ts";
import type { BoardCard, BoardNode } from "../../lib/tartan-ui.ts";
import { UiNodeView } from "../ext/nodes.ts";
import { Icon } from "../ds/index.ts";
import KanbanCard from "./KanbanCard.vue";

const props = defineProps<{
	board: BoardNode;
	/** Cards with a move in flight. */
	pending: Set<string>;
	/** The viewer may not move cards. */
	readonly?: boolean;
}>();
const emit = defineEmits<{ move: [id: string, column: string, lane: string | null]; dragging: [active: boolean] }>();

const DRAG_TYPE = "application/x-tartan-card";

const dragged = ref<{ id: string; from: string; lane: string | null } | null>(null);
const over = ref<string | null>(null);
const collapsed = reactive<Record<string, boolean>>({});

const hasLanes = computed(() => (props.board.lanes?.length ?? 0) > 0);
/** The rows: the lanes, or one unnamed lane. */
const lanes = computed(() =>
	hasLanes.value ? props.board.lanes!.map((l) => ({ id: l.id as string | null, title: l.title, header: l.header })) : [{ id: null, title: "", header: undefined }]
);
const grouped = computed(() => props.board.cards.some((c) => c.group !== undefined));
const gridColumns = computed(() => `repeat(${props.board.columns.length}, minmax(min(260px, 78vw), 1fr))`);

const laneKey = (lane: string | null) => lane ?? "\u0000none";

/** The select property the columns are (every column one of its options), if any. */
const columnDef = computed(() =>
	(props.board.defs ?? []).find(
		(d) => d.kind === "select" && props.board.columns.every((c) => d.options?.includes(c.id)),
	),
);
const exclude = computed(() => (columnDef.value ? [columnDef.value.name] : undefined));
/** A column's dot: its option's hue, else its tone, else a quiet ring. */
const dotOf = (column: { id: string; tone?: string }): Record<string, string> | undefined => {
	if (columnDef.value) return { "--dot": `var(--colors-label-${optionHue(columnDef.value, column.id)}-solid)` };
	if (column.tone && column.tone !== "neutral" && column.tone !== "muted") return { "--dot": `var(--colors-${column.tone}-solid)` };
	return undefined;
};
const columnTitle = (id: string) => props.board.columns.find((c) => c.id === id)?.title ?? id;

const onDragStart = (event: DragEvent, card: BoardCard, from: string, lane: string | null) => {
	dragged.value = { id: card.id, from, lane };
	emit("dragging", true);
	if (event.dataTransfer) {
		event.dataTransfer.effectAllowed = "move";
		event.dataTransfer.setData(DRAG_TYPE, card.id);
		event.dataTransfer.setData("text/plain", card.title);
	}
};
const onDragEnd = () => {
	dragged.value = null;
	over.value = null;
	emit("dragging", false);
};
const dropKey = (lane: string | null, column: string) => `${laneKey(lane)}\u0001${column}`;
const onDragOver = (event: DragEvent, lane: string | null, column: string) => {
	if (!dragged.value || props.readonly) return;
	event.preventDefault();
	if (event.dataTransfer) event.dataTransfer.dropEffect = "move";
	over.value = dropKey(lane, column);
};
const onDragLeave = (event: DragEvent, lane: string | null, column: string) => {
	const target = event.currentTarget as HTMLElement;
	if (event.relatedTarget instanceof Node && target.contains(event.relatedTarget)) return;
	if (over.value === dropKey(lane, column)) over.value = null;
};
const onDrop = (event: DragEvent, lane: string | null, column: string) => {
	event.preventDefault();
	if (props.readonly) return;
	const id = event.dataTransfer?.getData(DRAG_TYPE) || dragged.value?.id;
	const from = dragged.value;
	onDragEnd();
	if (!id) return;
	const laneMoved = props.board.moveLanes && from && from.lane !== lane;
	if (from?.from !== column || laneMoved) emit("move", id, column, laneMoved ? lane : null);
};

const styles = {
	// The board scrolls in both directions inside its own frame, so the column headers can
	// stick to its top while lanes scroll beneath them.
	scroller: css({
		// Positioned, so what it holds out of sight (the screen-reader text) scrolls with it
		// instead of widening the page.
		position: "relative",
		overflow: "auto",
		maxH: "calc(100dvh - 15rem)",
		minH: "80",
		pb: "3",
		mx: { base: "-4", md: "-6" },
		px: { base: "4", md: "6" },
		overscrollBehavior: "contain",
	}),
	grid: css({ display: "grid", columnGap: "3", rowGap: "2", minW: "fit-content" }),
	colHead: css({
		position: "sticky",
		top: 0,
		zIndex: 5,
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: "3",
		h: "10",
		bg: "bg.canvas",
		borderRadius: "xl",
		"[data-lanes=false] &": { bg: "bg.lane", borderBottomRadius: "0" },
		fontWeight: "semibold",
		fontSize: "md",
		color: "fg.default",
		"&[data-tone=muted]": { color: "fg.muted" },
	}),
	colDot: css({
		w: "2.5",
		h: "2.5",
		flexShrink: 0,
		borderRadius: "xs",
		borderWidth: "2px",
		borderColor: "var(--dot, token(colors.fg.subtle))",
		bg: "var(--dot, transparent)",
	}),
	colCount: css({
		color: "fg.subtle",
		fontSize: "sm",
		fontWeight: "medium",
		fontVariantNumeric: "tabular-nums",
	}),
	laneHead: css({
		gridColumn: "1 / -1",
		display: "flex",
		alignItems: "center",
		gap: "2",
		mt: "3",
		px: "1",
		h: "9",
		fontWeight: "semibold",
		fontSize: "md",
		color: "fg.default",
		cursor: "pointer",
		borderRadius: "md",
		textAlign: "left",
		_hover: { bg: "bg.subtle" },
		focusRing: "outside",
	}),
	laneChevron: css({
		color: "fg.subtle",
		transitionProperty: "transform",
		transitionDuration: "normal",
		transitionTimingFunction: "default",
		"&[data-collapsed=true]": { transform: "rotate(-90deg)" },
	}),
	laneCount: css({ fontSize: "sm", color: "fg.subtle", fontWeight: "normal" }),
	cell: css({
		display: "flex",
		flexDirection: "column",
		gap: "2",
		p: "2",
		minH: "28",
		bg: "bg.lane",
		borderRadius: "xl",
		// Without lanes, a column's cards sit under its header in one lane.
		"[data-lanes=false] &": { borderTopRadius: "0", mt: "-2", pt: "1" },
		borderWidth: "1px",
		borderColor: "transparent",
		transitionProperty: "background-color, border-color",
		transitionDuration: "fast",
		transitionTimingFunction: "default",
		"&[data-over=true]": { bg: "accent.subtle", borderColor: "accent.solid", borderStyle: "dashed" },
	}),
	// An empty cell is a faint drop zone: no words, until a card is being dragged.
	cellEmpty: css({
		flex: 1,
		display: "grid",
		placeItems: "center",
		color: "accent.fg",
		fontSize: "sm",
		fontWeight: "medium",
		borderRadius: "md",
		borderWidth: "1px",
		borderStyle: "dashed",
		borderColor: "transparent",
		minH: "20",
		"[data-dragging=true] &": { borderColor: "border.strong" },
		"[data-over=true] > &": { borderColor: "transparent", opacity: 1 },
	}),
	group: css({ display: "grid", gridTemplateColumns: "minmax(0, 1fr)", gap: "2", minW: 0 }),
	groupHead: css({
		display: "flex",
		alignItems: "center",
		gap: "1.5",
		px: "1",
		pt: "1",
		fontSize: "sm",
		fontWeight: "semibold",
		color: "fg.muted",
		"&[data-none=true]": { fontStyle: "italic" },
	}),
	srOnly: css({ srOnly: true }),
};
</script>

<template>
	<div :class="styles.scroller">
		<div :class="styles.grid" :style="{ gridTemplateColumns: gridColumns }" role="region" aria-label="Board" :data-lanes="hasLanes" :data-dragging="!!dragged">
			<div style="display: contents">
				<div v-for="column in props.board.columns" :key="column.id" :class="styles.colHead" :data-tone="column.tone">
					<span :class="styles.colDot" :style="dotOf(column)" aria-hidden="true" />
					<span>{{ column.title }}</span>
					<span :class="styles.colCount" :aria-label="`${columnCount(props.board, column.id)} cards`">
						{{ columnCount(props.board, column.id) }}
					</span>
				</div>
			</div>

			<template v-for="lane in lanes" :key="laneKey(lane.id)">
				<div v-if="hasLanes" style="display: contents">
					<button
						type="button"
						:class="styles.laneHead"
						:aria-expanded="!collapsed[laneKey(lane.id)]"
						@click="collapsed[laneKey(lane.id)] = !collapsed[laneKey(lane.id)]"
					>
						<Icon name="chevron-down" :class="styles.laneChevron" :data-collapsed="!!collapsed[laneKey(lane.id)]" />
						<UiNodeView v-if="lane.header" :node="lane.header" />
						<span v-else>{{ lane.title }}</span>
						<span :class="styles.laneCount">{{ laneCount(props.board, lane.id) }}</span>
					</button>
				</div>
				<div v-if="!collapsed[laneKey(lane.id)]" style="display: contents">
					<div
						v-for="column in props.board.columns"
						:key="column.id"
						role="group"
						:aria-label="`${column.title}${hasLanes ? `, ${lane.title}` : ''}`"
						:class="styles.cell"
						:data-over="over === dropKey(lane.id, column.id)"
						@dragover="onDragOver($event, lane.id, column.id)"
						@dragenter="onDragOver($event, lane.id, column.id)"
						@dragleave="onDragLeave($event, lane.id, column.id)"
						@drop="onDrop($event, lane.id, column.id)"
					>
						<div v-if="cellGroups(props.board, lane.id, column.id).length === 0" :class="styles.cellEmpty" data-empty-cell>
							<span v-if="dragged">Drop here</span><span v-else class="sr-only">{{ props.board.emptyText ?? "No cards" }}</span>
						</div>
						<template v-else>
							<section v-for="group in cellGroups(props.board, lane.id, column.id)" :key="group.group ?? '\u0000'" :class="styles.group">
								<h4 v-if="grouped" :class="styles.groupHead" :data-none="group.group === null">
									{{ group.group ?? "None" }} · {{ group.cards.length }}
								</h4>
								<KanbanCard
									v-for="card in group.cards"
									:key="card.id"
									:card="card"
									:columns="props.board.columns"
									:defs="props.board.defs ?? []"
									:chip-limit="props.board.chipLimit ?? 4"
									:exclude="exclude"
									:column="column.id"
									:pending="props.pending.has(card.id)"
									:dragging="dragged?.id === card.id"
									:readonly="props.readonly"
									@dragstart="onDragStart($event, card, column.id, lane.id)"
									@dragend="onDragEnd"
									@move="(to) => emit('move', card.id, to, null)"
								/>
							</section>
						</template>
					</div>
				</div>
			</template>
		</div>
	</div>
</template>
