<script setup lang="ts">
/** Chooses the colour palette: a tile per palette, woven in its own colours, light and dark. */
import { computed } from "vue";
import { css } from "styled-system/css";
import { PALETTES, type PaletteId } from "../../lib/palettes.ts";
import { settings } from "../../lib/settings.ts";
import { Icon } from "@tartan/design-system";
import Tartan from "./Tartan.vue";

const model = defineModel<PaletteId>({ required: true });
const props = defineProps<{ label?: string }>();
const dark = computed(() => {
	if (settings.theme === "dark") return true;
	if (settings.theme === "light") return false;
	return typeof document !== "undefined" && document.documentElement.dataset.theme === "dark";
});
const step = (event: KeyboardEvent) => {
	const delta = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
	if (!delta) return;
	event.preventDefault();
	const at = PALETTES.findIndex((p) => p.id === model.value);
	const next = PALETTES[(at + delta + PALETTES.length) % PALETTES.length]!;
	model.value = next.id;
	((event.currentTarget as HTMLElement).querySelector(`[data-palette-option="${next.id}"]`) as HTMLElement | null)?.focus();
};
const styles = {
	grid: css({ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(8.5rem, 1fr))", gap: "2.5", w: "full" }),
	tile: css({
		display: "grid",
		textAlign: "left",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
		bg: "bg.surface",
		cursor: "pointer",
		transitionProperty: "border-color, box-shadow",
		transitionDuration: "fast",
		focusRing: "outside",
		_hover: { borderColor: "border.strong" },
		"&[aria-checked=true]": { borderColor: "accent.solid", boxShadow: "0 0 0 1px token(colors.accent.solid)" },
	}),
	swatch: css({ h: "12", display: "block" }),
	row: css({ display: "flex", alignItems: "center", gap: "1.5", px: "2.5", py: "2", fontSize: "sm", fontWeight: "medium" }),
	chips: css({ display: "flex", gap: "1px", ml: "auto" }),
	chip: css({ w: "2.5", h: "2.5", borderRadius: "xs" }),
	check: css({ color: "accent.fg" }),
};
</script>

<template>
	<div :class="styles.grid" role="radiogroup" :aria-label="props.label ?? 'Palette'" @keydown="step">
		<button
			v-for="p in PALETTES"
			:key="p.id"
			type="button"
			role="radio"
			:class="styles.tile"
			:aria-checked="model === p.id"
			:tabindex="model === p.id ? 0 : -1"
			:data-palette-option="p.id"
			@click="model = p.id"
		>
			<Tartan
				:class="styles.swatch"
				:colours="{
					ground: (dark ? p.dark : p.light).accent,
					red: (dark ? p.dark : p.light).red,
					yellow: (dark ? p.dark : p.light).yellow,
					dark: (dark ? p.dark : p.light).base,
				}"
			/>
			<span :class="styles.row">
				<Icon v-if="model === p.id" name="check" :size="12" :class="styles.check" />
				{{ p.name }}
				<span :class="styles.chips" aria-hidden="true">
					<span v-for="c in ['base', 'surface', 'text', 'accent']" :key="c" :class="styles.chip" :style="{ background: (dark ? p.dark : p.light)[c as 'base'] , outline: '1px solid var(--colors-border-default)' }" />
				</span>
			</span>
		</button>
	</div>
</template>
