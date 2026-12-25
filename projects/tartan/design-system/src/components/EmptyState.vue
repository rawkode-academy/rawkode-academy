<script setup lang="ts">
/** Nothing here yet, and what would put something here. The default slot holds the actions. */
import { emptyState } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import type { IconName } from "./types.ts";

const props = defineProps<{ icon?: IconName; title?: string; description?: string }>();
const styles = emptyState();
</script>

<template>
	<div :class="styles.root">
		<Icon v-if="props.icon" :name="props.icon" :size="20" :class="styles.icon" />
		<div :class="styles.title"><slot name="title">{{ props.title }}</slot></div>
		<p v-if="$slots.description || props.description" :class="styles.description"><slot name="description">{{ props.description }}</slot></p>
		<div v-if="$slots.default" :class="styles.actions"><slot /></div>
	</div>
</template>
