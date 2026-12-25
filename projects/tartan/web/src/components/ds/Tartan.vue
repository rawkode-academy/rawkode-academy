<script setup lang="ts">
/**
 * A block of tartan: Tartan's house sett in the current palette, or one woven from a hue or
 * explicit colours. Decorative: a banner, a tile behind an icon, a group's avatar.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { HOUSE_TARTAN, settStripes, tartan } from "../../lib/tartan.ts";
import type { LabelHue } from "@tartan/design-system";

const props = withDefaults(
	defineProps<{
		/** Weave from a label hue (for a group or repo), else the house tartan. */
		hue?: LabelHue;
		/** Explicit colours: ground, then the stripes. */
		colours?: { ground: string; red: string; yellow: string; dark: string };
		radius?: "none" | "sm" | "md" | "lg" | "xl";
	}>(),
	{ radius: "none" },
);
const background = computed(() => {
	if (props.colours) {
		const c = props.colours;
		return tartan(c.ground, settStripes(c.ground, c.red, c.yellow, c.dark));
	}
	if (props.hue) {
		const hue = `var(--colors-label-${props.hue}-solid)`;
		return tartan(hue, settStripes(hue, "var(--colors-bg-canvas)", "var(--colors-warning-solid)", "var(--colors-fg-default)"));
	}
	return HOUSE_TARTAN;
});
const root = css({ display: "block", position: "relative", overflow: "hidden" });
</script>

<template>
	<span
		:class="root"
		:style="{
			background,
			borderRadius: props.radius === 'none' ? undefined : `var(--radii-${props.radius})`,
		}"
		aria-hidden="true"
	><slot /></span>
</template>
