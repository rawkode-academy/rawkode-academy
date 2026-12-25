<script setup lang="ts">
/**
 * A panel beside the control in the `trigger` slot. It closes on Escape or a press outside,
 * and hands focus back to the control. The body receives `{ close }`.
 */
import { computed, useId } from "vue";
import * as machine from "@zag-js/popover";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { popover } from "@tartan/design-system/recipes";
import IconButton from "./IconButton.vue";
import { Merge } from "./internal/slot.ts";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{
		title?: string;
		side?: "top" | "bottom" | "left" | "right";
		align?: "start" | "center" | "end";
		/** A CSS width, `20rem` by default. */
		width?: string;
		arrow?: boolean;
		/** No padding, for a list that fills the panel. */
		flush?: boolean;
		label?: string;
	}>(),
	{ side: "bottom", align: "start" },
);
defineOptions({ inheritAttrs: false });

const placement = computed(() => (props.align === "center" ? props.side : (`${props.side}-${props.align}` as const)));
const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `popover-${id}`,
		open: open.value,
		onOpenChange: (details: { open: boolean }) => (open.value = details.open),
		positioning: { placement: placement.value, gutter: props.arrow ? 10 : 6, strategy: "fixed" as const },
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const close = () => api.value.setOpen(false);
const styles = popover();
</script>

<template>
	<Merge v-bind="{ ...$attrs, ...api.getTriggerProps() }"><slot name="trigger" /></Merge>
	<Teleport v-if="api.open" to="body">
		<div v-bind="api.getPositionerProps()">
			<div
				v-bind="api.getContentProps()"
				:class="styles.content"
				:style="props.width ? { '--popover-width': props.width } : undefined"
				:aria-label="props.title ? undefined : props.label"
			>
				<div v-if="props.arrow" v-bind="api.getArrowProps()" :class="styles.arrow"><div v-bind="api.getArrowTipProps()" /></div>
				<div v-if="props.title" :class="styles.header">
					<span v-bind="api.getTitleProps()" :class="styles.title">{{ props.title }}</span>
					<IconButton icon="x" label="Close" size="xs" no-tooltip @click="close" />
				</div>
				<slot v-if="props.flush" :close="close" />
				<div v-else :class="styles.body"><slot :close="close" /></div>
			</div>
		</div>
	</Teleport>
</template>
