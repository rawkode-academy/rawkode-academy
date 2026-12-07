<script setup lang="ts">
/**
 * A square button that shows only an icon. `label` is required: it names the button for
 * screen readers and shows as a tooltip on hover and focus.
 */
import { computed } from "vue";
import { button, type ButtonVariantProps } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
import Spinner from "./Spinner.vue";
import Tooltip from "./Tooltip.vue";
import type { IconName } from "./types.ts";

const props = withDefaults(
	defineProps<{
		icon: IconName;
		label: string;
		variant?: NonNullable<ButtonVariantProps["variant"]>;
		size?: NonNullable<ButtonVariantProps["size"]>;
		type?: "button" | "submit";
		loading?: boolean;
		disabled?: boolean;
		/** Pressed state, for a toggle such as Bold in an editor toolbar. */
		pressed?: boolean;
		/** Hide the tooltip, where the label already shows next to the button. */
		noTooltip?: boolean;
		shortcut?: string[];
	}>(),
	{ variant: "ghost", size: "sm", type: "button", pressed: undefined },
);
defineOptions({ inheritAttrs: false });
const iconSize = computed(() => (props.size === "xs" ? 14 : props.size === "lg" ? 18 : 16));
</script>

<template>
	<Tooltip :content="props.label" :shortcut="props.shortcut" :disabled="props.noTooltip">
		<button
			v-bind="$attrs"
			:type="props.type"
			:class="button({ variant: props.variant, size: props.size, iconOnly: true })"
			:aria-label="props.label"
			:aria-pressed="props.pressed === undefined ? undefined : props.pressed"
			:aria-busy="props.loading || undefined"
			:disabled="props.disabled || props.loading"
			:data-pressed="props.pressed || undefined"
		>
			<Spinner v-if="props.loading" size="sm" />
			<Icon v-else :name="props.icon" :size="iconSize" />
		</button>
	</Tooltip>
</template>
