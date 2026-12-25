<script setup lang="ts">
/**
 * A routed view owns both its content and its controls. Move the latter into
 * the page's work outlet without losing their input state on a side switch.
 * A standalone view renders both in place.
 */
import { inject, shallowRef } from "vue";
import { Section } from "./ds/index.ts";
import { workOutlet } from "../lib/layout.ts";

defineProps<{ title?: string }>();
const target = inject(workOutlet, shallowRef(null));
</script>

<template>
	<Teleport :to="target ?? 'body'" :disabled="!target">
		<Section v-if="title" :title="title"><slot /></Section>
		<slot v-else />
	</Teleport>
</template>
