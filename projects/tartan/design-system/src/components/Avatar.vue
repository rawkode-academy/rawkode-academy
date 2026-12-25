<script setup lang="ts">
/** A person or an org: their picture, or their initials. */
import { computed, ref, watch } from "vue";
import { avatar } from "@tartan/design-system/recipes";
import { hueOf } from "../lib/hue.ts";

const props = withDefaults(
	defineProps<{
		name: string;
		src?: string | null;
		size?: "xs" | "sm" | "md" | "lg" | "xl";
		shape?: "circle" | "square";
		/** Say the name to screen readers, where it isn't already beside the picture. */
		label?: boolean;
		/** Ink on paper instead of a hue of its own: for you, in the top corner. */
		plain?: boolean;
	}>(),
	{ size: "md", shape: "circle" },
);
const failed = ref(false);
watch(() => props.src, () => (failed.value = false));
const initials = computed(() => {
	const words = props.name.replace(/^[@.]+/, "").split(/[\s._@-]+/).filter(Boolean);
	if (!words.length) return "?";
	return (words.length > 1 && props.size !== "xs" ? words[0]![0]! + words[1]![0]! : words[0]![0]!).toUpperCase();
});
</script>

<template>
	<span
		:class="avatar({ size: props.size, shape: props.shape, hue: props.plain ? undefined : hueOf(props.name) })"
		:title="props.label ? props.name : undefined"
		:role="props.label ? 'img' : undefined"
		:aria-label="props.label ? props.name : undefined"
		:aria-hidden="props.label ? undefined : 'true'"
	>
		<img v-if="props.src && !failed" :src="props.src" alt="" style="width: 100%; height: 100%; object-fit: cover" @error="failed = true" />
		<template v-else>{{ initials }}</template>
	</span>
</template>
