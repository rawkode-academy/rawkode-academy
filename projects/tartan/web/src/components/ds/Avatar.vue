<script setup lang="ts">
/**
 * A person or an org: their picture, else their initials on a hue chosen from the name, so the
 * same person is the same colour everywhere.
 */
import { computed, ref, watch } from "vue";
import { avatar } from "styled-system/recipes";
import { hueOf } from "../../lib/hue.ts";

const props = withDefaults(
	defineProps<{ name: string; src?: string | null; size?: "xs" | "sm" | "md" | "lg" | "xl"; shape?: "circle" | "square"; label?: boolean }>(),
	{ size: "md", shape: "circle" },
);

const initials = computed(() => {
	const words = props.name.replace(/^[@.]+/, "").split(/[\s._@-]+/).filter(Boolean);
	if (!words.length) return "?";
	return (words.length > 1 && props.size !== "xs" ? words[0]![0]! + words[1]![0]! : words[0]![0]!).toUpperCase();
});
const hue = computed(() => hueOf(props.name));
const failed = ref(false);
watch(() => props.src, () => (failed.value = false));
const img = { width: "100%", height: "100%", objectFit: "cover" } as const;
</script>

<template>
	<span
		:class="avatar({ size: props.size, shape: props.shape, hue })"
		:title="props.label ? props.name : undefined"
		:role="props.label ? 'img' : undefined"
		:aria-label="props.label ? props.name : undefined"
		:aria-hidden="props.label ? undefined : 'true'"
	>
		<img v-if="props.src && !failed" :src="props.src" alt="" :style="img" @error="failed = true" />
		<template v-else>{{ initials }}</template>
	</span>
</template>
