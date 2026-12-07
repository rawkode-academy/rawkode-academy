<script setup lang="ts">
/**
 * A machine identifier (a commit SHA, DID, account id or `#n`) in the mono face. Long ids
 * are shortened to `chars` with the whole id in the tooltip; clicking copies the whole id
 * unless `copy` is false (as inside a link, whose click belongs to the link).
 */
import { computed, ref } from "vue";
import { css, cx } from "styled-system/css";

const props = withDefaults(
	defineProps<{
		value: string;
		/** What to show, when not the value itself, such as `#12` for issue 12. */
		display?: string;
		/** Shows at most this many characters, ending in `…`. */
		chars?: number;
		/** Shortens to `chars` without the `…`, as a short commit id reads. */
		bare?: boolean;
		copy?: boolean;
		/** Muted, for ids that support a line rather than lead it. */
		muted?: boolean;
	}>(),
	{ copy: true },
);

const shown = computed(() => {
	const text = props.display ?? props.value;
	return props.chars && text.length > props.chars ? `${text.slice(0, props.chars)}${props.bare ? "" : "…"}` : text;
});
const copied = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;

const copyValue = async () => {
	try {
		await navigator.clipboard.writeText(props.value);
		copied.value = true;
		clearTimeout(timer);
		timer = setTimeout(() => (copied.value = false), 1400);
	} catch {
		// No clipboard (an insecure context): the id stays selectable.
	}
};

const styles = {
	id: css({
		display: "inline-block",
		maxW: "full",
		verticalAlign: "bottom",
		fontFamily: "mono",
		fontSize: "0.92em",
		fontFeatureSettings: "normal",
		fontVariantNumeric: "tabular-nums",
		color: "fg.default",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
	}),
	muted: css({ color: "fg.muted" }),
	button: css({
		cursor: "copy",
		borderRadius: "sm",
		px: "0.5",
		mx: "-0.5",
		transitionProperty: "background-color",
		transitionDuration: "fast",
		transitionTimingFunction: "default",
		focusRing: "outside",
		_hover: { bg: "bg.hover", color: "fg.default" },
		"&[data-copied=true]": { bg: "accent.subtle", color: "accent.fg" },
	}),
};
</script>

<template>
	<button
		v-if="props.copy"
		type="button"
		:class="cx(styles.id, styles.button, props.muted && styles.muted)"
		:title="copied ? 'Copied' : `${props.value} (click to copy)`"
		:aria-label="`${props.value}. Copy`"
		:data-copied="copied"
		data-id
		@click.stop.prevent="copyValue"
	>{{ shown }}</button>
	<span v-else :class="cx(styles.id, props.muted && styles.muted)" :title="props.value" data-id>{{ shown }}</span>
</template>
