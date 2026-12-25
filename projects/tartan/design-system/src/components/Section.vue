<script setup lang="ts">
/**
 * A part of either side: a heading, how much there is, and one link at the far end in the
 * `action` slot. `lead` is for the one thing on the page that wants doing. `from` names the
 * extension a section belongs to.
 */
import { computed, useId } from "vue";
import { section } from "@tartan/design-system/recipes";

const props = withDefaults(defineProps<{ title: string; count?: string | number; lead?: boolean; from?: string; as?: "h2" | "h3" }>(), { as: "h2" });
const id = useId();
const styles = computed(() => section({ lead: props.lead }));
</script>

<template>
	<section :class="styles.root" :aria-labelledby="id">
		<div :class="styles.head">
			<component :is="props.as" :id="id" :class="styles.title"><slot name="title">{{ props.title }}</slot></component>
			<span v-if="props.count !== undefined" :class="styles.count">{{ props.count }}</span>
			<span v-if="props.from" :class="styles.from">from {{ props.from }}</span>
			<span v-if="$slots.action" :class="styles.action"><slot name="action" /></span>
		</div>
		<div :class="styles.body"><slot /></div>
	</section>
</template>
