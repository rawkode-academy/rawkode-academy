<script setup lang="ts">
/** A repository's own icon, or its first letter until it has one. */
import { ref, watch } from "vue";
import { repoIcon } from "@tartan/design-system/recipes";
import Avatar from "./Avatar.vue";

const props = withDefaults(defineProps<{ name: string; src?: string | null; size?: "sm" | "md" | "lg" }>(), { size: "md" });
const failed = ref(false);
watch(() => props.src, () => (failed.value = false));
const letter = { sm: "sm", md: "lg", lg: "xl" } as const;
</script>

<template>
	<img v-if="props.src && !failed" :src="props.src" alt="" :class="repoIcon({ size: props.size })" @error="failed = true" />
	<Avatar v-else :name="props.name.slice(0, 1)" shape="square" :size="letter[props.size]" />
</template>
