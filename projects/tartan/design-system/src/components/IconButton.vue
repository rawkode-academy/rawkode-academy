<script setup lang="ts">
/** A square button with only an icon. Its `label` names it for screen readers and shows as a tooltip. */
import { computed } from "vue";
import { button, type ButtonVariantProps } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import { Press } from "./internal/Press.ts";
import Spinner from "./Spinner.vue";
import Tooltip from "./Tooltip.vue";
import type { IconName, To } from "./types.ts";

const props = withDefaults(
	defineProps<{
		icon: IconName;
		label: string;
		variant?: NonNullable<ButtonVariantProps["variant"]>;
		size?: NonNullable<ButtonVariantProps["size"]>;
		type?: "button" | "submit";
		loading?: boolean;
		disabled?: boolean;
		/** Pressed or not, for a toggle such as Bold in an editor. */
		pressed?: boolean;
		/** No tooltip, where the label already shows beside the button. */
		noTooltip?: boolean;
		shortcut?: string[];
		to?: To;
		href?: string;
	}>(),
	{ variant: "ghost", size: "sm", type: "button", pressed: undefined },
);
defineOptions({ inheritAttrs: false });
const iconSize = computed(() => (props.size === "xs" ? 14 : props.size === "lg" ? 20 : 16));
const own = computed(() =>
	props.to !== undefined || props.href !== undefined ? {} : { type: props.type, disabled: props.disabled || props.loading },
);
</script>

<template>
	<Tooltip :content="props.label" :shortcut="props.shortcut" :disabled="props.noTooltip">
		<Press
			v-bind="{ ...own, ...$attrs }"
			:to="props.to"
			:href="props.href"
			:class="button({ variant: props.variant, size: props.size, iconOnly: true })"
			:aria-label="props.label"
			:aria-pressed="props.pressed"
			:aria-busy="props.loading || undefined"
			:data-pressed="props.pressed ? '' : undefined"
		>
			<Spinner v-if="props.loading" size="sm" />
			<Icon v-else :name="props.icon" :size="iconSize" />
		</Press>
	</Tooltip>
</template>
