<script setup lang="ts">
/** Something true about this page now and, where it helps, what to do about it. */
import { computed } from "vue";
import { alert } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import type { Tone } from "./types.ts";

const props = withDefaults(defineProps<{ tone?: Tone; title?: string }>(), { tone: "info" });
const styles = computed(() => alert({ tone: props.tone }));
const ICON = { neutral: "info", info: "info", success: "check", warning: "alert", danger: "alert" } as const;
</script>

<template>
	<div :class="styles.root" :role="props.tone === 'danger' ? 'alert' : 'status'">
		<Icon :name="ICON[props.tone]" :class="styles.icon" />
		<div :class="styles.content">
			<div v-if="props.title" :class="styles.title">{{ props.title }}</div>
			<div v-if="$slots.default" :class="styles.description"><slot /></div>
		</div>
		<div v-if="$slots.actions" :class="styles.actions"><slot name="actions" /></div>
	</div>
</template>
