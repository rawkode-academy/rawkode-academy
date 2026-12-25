<script setup lang="ts">
/** A short word about something: in a tone for a state, in a hue for a label. */
import { css } from "@tartan/design-system/css";
import { badge, chip } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import type { IconName, LabelHue, Tone } from "./types.ts";

const props = defineProps<{ tone?: Tone | "muted" | "accent"; hue?: LabelHue; icon?: IconName; dot?: boolean }>();
const dot = css({ w: "1.5", h: "1.5", borderRadius: "full", bg: "currentColor", flexShrink: 0 });
</script>

<template>
	<span :class="props.hue ? chip({ hue: props.hue }) : badge({ tone: props.tone ?? 'neutral' })">
		<span v-if="props.dot" :class="dot" aria-hidden="true" />
		<Icon v-else-if="props.icon" :name="props.icon" :size="12" />
		<slot />
	</span>
</template>
