<script setup lang="ts">
/** Tartan's mark: a small plaid sett in the forge's loden, madder and ochre (`sett.*` tokens). */
import { css } from "styled-system/css";

const props = defineProps<{ size?: number }>();

const fills = {
	ground: css({ fill: "sett.ground" }),
	madder: css({ fill: "sett.madder" }),
	ochre: css({ fill: "sett.ochre" }),
};
</script>

<template>
	<svg
		:width="props.size ?? 24"
		:height="props.size ?? 24"
		viewBox="0 0 32 32"
		aria-hidden="true"
		focusable="false"
	>
		<rect width="32" height="32" rx="7" :class="fills.ground" />
		<g opacity="0.85" :class="fills.madder">
			<rect x="6" width="5" height="32" />
			<rect x="21" width="5" height="32" />
			<rect y="6" width="32" height="5" opacity="0.8" />
			<rect y="21" width="32" height="5" opacity="0.8" />
		</g>
		<g :class="fills.ochre" opacity="0.9">
			<rect x="15" width="2" height="32" />
			<rect y="15" width="32" height="2" />
		</g>
	</svg>
</template>
