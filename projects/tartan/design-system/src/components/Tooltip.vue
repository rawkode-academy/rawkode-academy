<script setup lang="ts">
/**
 * A hint for the control in the default slot, after a moment's hover or at once on keyboard
 * focus. Touch screens never show it, so it can't be the only place something is said.
 */
import { computed, mergeProps, useId } from "vue";
import * as machine from "@zag-js/tooltip";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { tooltip } from "@tartan/design-system/recipes";
import { Merge } from "./internal/slot.ts";
import Kbd from "./Kbd.vue";

const props = withDefaults(
	defineProps<{ content?: string; side?: "top" | "bottom" | "left" | "right"; shortcut?: string[]; disabled?: boolean; delay?: number }>(),
	{ side: "top", delay: 400 },
);
defineOptions({ inheritAttrs: false });
const slots = defineSlots<{ default(): unknown; content?(): unknown }>();
const off = computed(() => props.disabled || (!props.content && !slots.content));

const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `tip-${id}`,
		openDelay: props.delay,
		closeDelay: 0,
		disabled: off.value,
		positioning: { placement: props.side, gutter: 6, strategy: "fixed" as const },
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
</script>

<template>
	<Merge yield v-bind="off ? $attrs : mergeProps(api.getTriggerProps() as Record<string, unknown>, $attrs)"><slot /></Merge>
	<Teleport v-if="api.open && !off" to="body">
		<div v-bind="api.getPositionerProps()">
			<div v-bind="api.getContentProps()" :class="tooltip()">
				<slot name="content">{{ props.content }}</slot>
				<Kbd v-if="props.shortcut" :keys="props.shortcut" tone="inverse" />
			</div>
		</div>
	</Teleport>
</template>
