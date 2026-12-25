<script setup lang="ts">
/**
 * A pull request, an issue, a build: its state, its name and a line about it. Its name is the
 * link. With `pick`, or `current`, the whole row is one thing to press.
 */
import { computed } from "vue";
import { item } from "@tartan/design-system/recipes";
import { Press } from "./internal/Press.ts";
import StatusMark from "./StatusMark.vue";
import type { Status, To } from "./types.ts";

const props = withDefaults(
	defineProps<{
		title: string;
		status?: Status;
		/** Says the state aloud, where the line below doesn't. */
		statusLabel?: string;
		meta?: string;
		to?: To;
		href?: string;
		/** The row is a button that is on or off. */
		pick?: boolean;
		picked?: boolean;
		/** The row is a link, and this is the page it leads to. */
		current?: boolean;
		size?: "sm" | "md";
	}>(),
	{ size: "md", current: undefined },
);
const emit = defineEmits<{ pick: [] }>();
const styles = computed(() => item({ size: props.size }));
const whole = computed(() => props.pick || props.current !== undefined);
const row = computed(() =>
	props.pick
		? { as: "button", "data-row": "", "aria-pressed": props.picked, onClick: () => emit("pick") }
		: props.current !== undefined
			? { to: props.to, href: props.href, "data-row": "", "aria-current": props.current ? ("page" as const) : undefined }
			: { as: "div" },
);
</script>

<template>
	<Press v-bind="row" :class="styles.root">
		<span v-if="props.status || $slots.mark" :class="styles.mark"><slot name="mark"><StatusMark v-if="props.status" :status="props.status" :size="props.size === 'sm' ? 14 : 16" :label="props.statusLabel" /></slot></span>
		<span :class="styles.body">
			<Press v-if="!whole" as="span" :to="props.to" :href="props.href" :class="styles.title">{{ props.title }}</Press>
			<span v-else :class="styles.title">{{ props.title }}</span>
			<span v-if="props.meta || $slots.meta" :class="styles.meta"><slot name="meta">{{ props.meta }}</slot></span>
		</span>
		<span v-if="$slots.end" :class="styles.end"><slot name="end" /></span>
	</Press>
</template>
