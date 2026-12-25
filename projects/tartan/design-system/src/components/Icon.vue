<script setup lang="ts">
/** A stroked icon in the colour of the text around it. Decorative unless given a label. */
import { icons, type IconName } from "./icons.ts";

const props = withDefaults(defineProps<{ name: IconName; size?: number; label?: string }>(), { size: 16 });
const dots = (name: IconName) => name === "grip" || name === "more";
</script>

<template>
	<svg
		:width="props.size"
		:height="props.size"
		viewBox="0 0 24 24"
		fill="none"
		stroke="currentColor"
		:stroke-width="dots(props.name) ? 3.2 : 2"
		stroke-linecap="round"
		stroke-linejoin="round"
		:role="props.label ? 'img' : undefined"
		:aria-label="props.label"
		:aria-hidden="props.label ? undefined : 'true'"
		focusable="false"
		style="flex-shrink: 0"
	>
		<path v-for="d in icons[props.name]" :key="d" :d="d" />
	</svg>
</template>
