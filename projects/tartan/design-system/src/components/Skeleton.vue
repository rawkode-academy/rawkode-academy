<script setup lang="ts">
/** The shape of what is loading, so the page doesn't jump when it arrives. */
import { css } from "@tartan/design-system/css";

const props = withDefaults(defineProps<{ rows?: number; variant?: "rows" | "tiles" | "board" | "page" }>(), { rows: 4, variant: "rows" });
const bone = css({ display: "block", bg: "bg.muted", borderRadius: "sm", animation: "pulse" });
const styles = {
	page: css({ display: "grid", gap: "6" }),
	rows: css({ display: "grid" }),
	row: css({ display: "flex", alignItems: "center", gap: "3", h: "14" }),
	tiles: css({ display: "grid", gridTemplateColumns: { base: "1fr", sm: "repeat(2, 1fr)" }, columnGap: "8" }),
	board: css({ display: "grid", gridTemplateColumns: "repeat(4, minmax(13rem, 1fr))", gap: "3", overflow: "hidden" }),
	lines: css({ display: "grid", gap: "2", flex: "1" }),
	mark: css({ w: "5", h: "5", flexShrink: 0 }),
};
const widths = ["42%", "58%", "36%", "50%", "64%", "46%"];
const width = (i: number) => widths[i % widths.length];
</script>

<template>
	<div v-if="props.variant === 'board'" :class="styles.board" role="status" aria-busy="true" aria-label="Loading">
		<span v-for="i in props.rows" :key="i" :class="bone" style="height: 20rem" />
	</div>
	<div v-else :class="props.variant === 'page' ? styles.page : undefined" role="status" aria-busy="true" aria-label="Loading">
		<div v-if="props.variant === 'page'" :class="styles.lines">
			<span :class="bone" style="height: 28px; width: 14rem" />
			<span :class="bone" style="height: 14px; width: min(20rem, 80%)" />
		</div>
		<div :class="props.variant === 'tiles' ? styles.tiles : styles.rows">
			<div v-for="i in props.rows" :key="i" :class="styles.row">
				<span :class="[bone, styles.mark]" />
				<span :class="styles.lines"><span :class="bone" :style="{ height: '12px', width: width(i) }" /><span :class="bone" style="height: 10px; width: 24%" /></span>
			</div>
		</div>
	</div>
</template>
