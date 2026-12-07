<script setup lang="ts">
/**
 * Placeholder shapes while a list loads, so the layout does not jump when it arrives: `rows`
 * as a list in one surface, `tiles` as a grid of cards, `board` as lanes, and `page` as a page
 * header above a list.
 */
import { css } from "styled-system/css";

const props = defineProps<{ rows?: number; variant?: "rows" | "tiles" | "board" | "page" }>();

const bone = css({ bg: "bg.muted", borderRadius: "sm", animation: "pulse", opacity: 0.7 });
const styles = {
	list: css({
		display: "grid",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		overflow: "hidden",
		"& > div + div": { borderTopWidth: "1px", borderColor: "border.subtle" },
	}),
	row: css({ display: "flex", alignItems: "center", gap: "3", h: "14", px: "4" }),
	tiles: css({
		display: "grid",
		gridTemplateColumns: { base: "1fr", sm: "repeat(2, 1fr)", xl: "repeat(3, 1fr)" },
		gap: "3",
	}),
	tile: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		h: "20",
		px: "4",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
	}),
	board: css({ display: "grid", gridTemplateColumns: "repeat(4, minmax(220px, 1fr))", gap: "3", overflow: "hidden" }),
	column: css({ h: "80", bg: "bg.subtle", borderRadius: "lg", borderWidth: "1px", borderColor: "border.default", animation: "pulse" }),
	page: css({ display: "grid", gap: "6" }),
	header: css({ display: "grid", gap: "2.5", py: "1" }),
	square: css({ w: "8", h: "8", flexShrink: 0, borderRadius: "md" }),
	lines: css({ display: "grid", gap: "2", flex: 1 }),
};
const widths = ["42%", "58%", "36%", "50%", "64%", "46%"];
</script>

<template>
	<div v-if="props.variant === 'board'" :class="styles.board" aria-busy="true" aria-label="Loading">
		<div v-for="i in props.rows ?? 4" :key="i" :class="styles.column" />
	</div>
	<div v-else-if="props.variant === 'tiles'" :class="styles.tiles" aria-busy="true" aria-label="Loading">
		<div v-for="i in props.rows ?? 4" :key="i" :class="styles.tile">
			<span :class="[bone, styles.square]" style="width: 40px; height: 40px" />
			<span :class="styles.lines">
				<span :class="bone" :style="{ height: '12px', width: widths[i % widths.length] }" />
				<span :class="bone" style="height: 10px; width: 28%" />
			</span>
		</div>
	</div>
	<div v-else :class="props.variant === 'page' ? styles.page : undefined" aria-busy="true" aria-label="Loading">
		<div v-if="props.variant === 'page'" :class="styles.header">
			<span :class="bone" style="height: 22px; width: 220px" />
			<span :class="bone" style="height: 12px; width: 320px; max-width: 80%" />
		</div>
		<div :class="styles.list">
			<div v-for="i in props.rows ?? 4" :key="i" :class="styles.row">
				<span :class="[bone, styles.square]" />
				<span :class="styles.lines">
					<span :class="bone" :style="{ height: '10px', width: widths[i % widths.length] }" />
					<span :class="bone" style="height: 8px; width: 22%" />
				</span>
			</div>
		</div>
	</div>
</template>
