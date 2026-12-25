<script setup lang="ts">
/** Rendered Markdown: a README, a description. Pass elements in the slot, or `html` you have made safe. */
import { prose } from "@tartan/design-system/recipes";

const props = withDefaults(defineProps<{ html?: string; size?: "md" | "lg" }>(), { size: "md" });
</script>

<template>
	<!-- eslint-disable-next-line vue/no-v-html -- the caller makes `html` safe -->
	<div v-if="props.html !== undefined" :class="prose({ size: props.size })" v-html="props.html" />
	<div v-else :class="prose({ size: props.size })"><slot /></div>
</template>
