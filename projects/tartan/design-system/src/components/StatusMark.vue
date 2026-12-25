<script setup lang="ts">
/**
 * The state of something. Each has a shape of its own, so none is told by colour alone.
 * Decorative unless given a label: say the state in words beside it, or here.
 */
import { statusMark } from "@tartan/design-system/recipes";
import type { Status } from "./types.ts";

const props = withDefaults(defineProps<{ status: Status; size?: number; label?: string }>(), { size: 16 });
</script>

<template>
	<svg
		:class="statusMark({ status: props.status })"
		:width="props.size"
		:height="props.size"
		viewBox="0 0 16 16"
		fill="none"
		stroke="currentColor"
		stroke-width="1.5"
		stroke-linecap="round"
		stroke-linejoin="round"
		:role="props.label ? 'img' : undefined"
		:aria-label="props.label"
		:aria-hidden="props.label ? undefined : 'true'"
		:data-status="props.status"
	>
		<g v-if="props.status === 'open'"><circle cx="4.5" cy="3.5" r="1.8" /><circle cx="4.5" cy="12.5" r="1.8" /><circle cx="11.5" cy="12.5" r="1.8" /><path d="M4.5 5.3v5.4M11.5 10.7V7.5A2.5 2.5 0 0 0 9 5H7.6" /></g>
		<g v-else-if="props.status === 'landed'"><circle cx="4.5" cy="3.5" r="1.8" /><circle cx="4.5" cy="12.5" r="1.8" /><circle cx="11.5" cy="8.6" r="1.8" /><path d="M4.5 5.3v5.4M4.5 5.6c.4 2 2.4 3 5.2 3" /></g>
		<circle v-else-if="props.status === 'draft'" cx="8" cy="8" r="5.6" stroke-dasharray="2.4 2" />
		<g v-else-if="props.status === 'running'"><circle cx="8" cy="8" r="6" opacity=".35" /><path data-turning d="M8 2a6 6 0 0 1 6 6" /></g>
		<g v-else>
			<circle cx="8" cy="8" r="6" />
			<path v-if="props.status === 'passed'" d="M5.4 8.2l1.8 1.8 3.5-3.8" />
			<path v-else-if="props.status === 'failed'" d="M6 6l4 4M10 6l-4 4" />
			<path v-else-if="props.status === 'waiting'" d="M8 4.8V8l2.2 1.4" />
			<path v-else-if="props.status === 'closed'" d="M5.4 8h5.2" />
			<circle v-else-if="props.status === 'issue'" cx="8" cy="8" r="1.3" fill="currentColor" />
		</g>
	</svg>
</template>
