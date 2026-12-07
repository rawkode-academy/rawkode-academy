<script setup lang="ts">
/**
 * A panel anchored to the control in the `trigger` slot. It traps no focus but returns focus to
 * the trigger on close, and closes on Escape or a click outside.
 */
import { PopoverArrow, PopoverClose, PopoverContent, PopoverPortal, PopoverRoot, PopoverTrigger } from "reka-ui";
import { popover } from "styled-system/recipes";
import IconButton from "./IconButton.vue";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{
		title?: string;
		side?: "top" | "bottom" | "left" | "right";
		align?: "start" | "center" | "end";
		/** A CSS width, `20rem` by default. */
		width?: string;
		arrow?: boolean;
		/** No padding: for a list or picker that fills the panel. */
		flush?: boolean;
		label?: string;
	}>(),
	{ side: "bottom", align: "start" },
);
const styles = popover();
</script>

<template>
	<PopoverRoot v-model:open="open">
		<PopoverTrigger as-child><slot name="trigger" /></PopoverTrigger>
		<PopoverPortal>
			<PopoverContent
				:side="props.side"
				:align="props.align"
				:side-offset="6"
				:collision-padding="8"
				:class="styles.content"
				:style="props.width ? { '--popover-width': props.width } : undefined"
				:aria-label="props.label ?? props.title"
			>
				<div v-if="props.title" :class="styles.header">
					<span :class="styles.title">{{ props.title }}</span>
					<PopoverClose as-child><IconButton icon="x" label="Close" size="xs" no-tooltip /></PopoverClose>
				</div>
				<slot v-if="props.flush" :close="() => (open = false)" />
				<div v-else :class="styles.body"><slot :close="() => (open = false)" /></div>
				<PopoverArrow v-if="props.arrow" :class="styles.arrow" :width="12" :height="6" />
			</PopoverContent>
		</PopoverPortal>
	</PopoverRoot>
</template>
