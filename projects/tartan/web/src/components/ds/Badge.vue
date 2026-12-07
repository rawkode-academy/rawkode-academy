<script setup lang="ts">
/** A small label for a kind, count or status, in a tone; or a coloured label in a hue. */
import { css } from "styled-system/css";
import { badge, chip } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
import type { IconName, LabelHue, Tone } from "./types.ts";

const props = defineProps<{ tone?: Tone | "muted" | "accent"; hue?: LabelHue; icon?: IconName; dot?: boolean }>();
const dotStyle = css({ w: "1.5", h: "1.5", borderRadius: "full", bg: "currentColor", flexShrink: 0 });
</script>

<template>
	<span :class="props.hue ? chip({ hue: props.hue }) : badge({ tone: props.tone ?? 'neutral' })">
		<span v-if="props.dot" :class="dotStyle" aria-hidden="true" />
		<Icon v-else-if="props.icon" :name="props.icon" :size="12" />
		<slot />
	</span>
</template>
