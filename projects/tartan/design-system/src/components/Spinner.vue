<script setup lang="ts">
/** Something is happening. Decorative unless given a label. */
import { spinner } from "@tartan/design-system/recipes";

const props = withDefaults(defineProps<{ size?: "sm" | "md" | "lg"; label?: string }>(), { size: "md" });
</script>

<template>
	<span
		:class="spinner({ size: props.size })"
		:role="props.label ? 'status' : undefined"
		:aria-label="props.label"
		:aria-hidden="props.label ? undefined : 'true'"
	/>
</template>
