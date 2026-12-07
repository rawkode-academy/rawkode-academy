<script setup lang="ts">
/**
 * A button, or a link styled as one when given `to` (a route) or `href`. One `solid` call to
 * action per view; `outline`, `ghost` and `subtle` for the rest. While `loading` it shows a
 * spinner, keeps its width and refuses presses.
 */
import { computed } from "vue";
import { RouterLink, type RouteLocationRaw } from "vue-router";
import { cx } from "styled-system/css";
import { button, type ButtonVariantProps } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
import Spinner from "./Spinner.vue";
import type { IconName } from "./types.ts";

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
		to?: RouteLocationRaw;
		href?: string;
	}>(),
	{ variant: "outline", size: "md", type: "button" },
);

const iconSize = computed(() => (props.size === "xs" ? 12 : props.size === "lg" ? 16 : 14));
const tag = computed(() => (props.to ? RouterLink : props.href ? "a" : "button"));
const attrs = computed(() =>
	props.to
		? { to: props.to }
		: props.href
			? { href: props.href }
			: { type: props.type, disabled: props.disabled || props.loading },
);
</script>

<template>
	<component
		:is="tag"
		v-bind="attrs"
		:class="cx(button({ variant: props.variant, size: props.size, full: props.full }))"
		:aria-busy="props.loading || undefined"
		:aria-disabled="(props.to || props.href) && props.disabled ? 'true' : undefined"
		:data-loading="props.loading || undefined"
	>
		<Spinner v-if="props.loading" size="sm" />
		<Icon v-else-if="props.icon" :name="props.icon" :size="iconSize" />
		<slot />
		<Icon v-if="props.iconEnd" :name="props.iconEnd" :size="iconSize" />
	</component>
</template>
