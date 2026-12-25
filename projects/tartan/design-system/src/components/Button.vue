<script setup lang="ts">
/**
 * A button, or a link drawn as one when given `to` or `href`. One `solid` in a view, `outline`
 * for the rest. While `loading` it shows a spinner and refuses presses.
 */
import { computed } from "vue";
import { button, type ButtonVariantProps } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import { Press } from "./internal/Press.ts";
import Spinner from "./Spinner.vue";
import type { IconName, To } from "./types.ts";

const props = withDefaults(
	defineProps<{
		variant?: NonNullable<ButtonVariantProps["variant"]>;
		size?: NonNullable<ButtonVariantProps["size"]>;
		type?: "button" | "submit" | "reset";
		icon?: IconName;
		iconEnd?: IconName;
		loading?: boolean;
		disabled?: boolean;
		full?: boolean;
		to?: To;
		href?: string;
	}>(),
	{ variant: "outline", size: "md", type: "button" },
);

defineOptions({ inheritAttrs: false });
const iconSize = computed(() => (props.size === "xs" ? 12 : props.size === "lg" ? 18 : 16));
const isLink = computed(() => props.to !== undefined || props.href !== undefined);
const attrs = computed(() =>
	isLink.value ? { "aria-disabled": props.disabled || undefined } : { type: props.type, disabled: props.disabled || props.loading },
);
const refuse = (event: MouseEvent) => {
	if (!isLink.value || !props.disabled) return;
	event.preventDefault();
	event.stopImmediatePropagation();
};
</script>

<template>
	<Press
		:to="props.to"
		:href="props.href"
		v-bind="{ ...attrs, ...$attrs }"
		:class="button({ variant: props.variant, size: props.size, full: props.full })"
		:aria-busy="props.loading || undefined"
		@click.capture="refuse"
	>
		<Spinner v-if="props.loading" size="sm" />
		<Icon v-else-if="props.icon" :name="props.icon" :size="iconSize" />
		<slot />
		<Icon v-if="props.iconEnd" :name="props.iconEnd" :size="iconSize" />
	</Press>
</template>
