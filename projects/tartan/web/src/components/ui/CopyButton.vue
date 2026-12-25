<script setup lang="ts">
/**
 * Copies text to the clipboard and says so for a moment. `iconOnly` keeps it square, for a
 * field that already shows what it copies; its label still names it for screen readers.
 */
import { ref } from "vue";
import { css } from "styled-system/css";
import { button } from "styled-system/recipes";
import { Icon } from "../ds/index.ts";

const props = withDefaults(
	defineProps<{ text: string; label?: string; iconOnly?: boolean; size?: "xs" | "sm" }>(),
	{ size: "xs" },
);
const copied = ref(false);
let timer: ReturnType<typeof setTimeout> | undefined;

const copy = async () => {
	try {
		await navigator.clipboard.writeText(props.text);
	} catch {
		// Clipboard access needs a secure context; fall back to a hidden text area.
		const area = document.createElement("textarea");
		area.value = props.text;
		area.setAttribute("readonly", "");
		area.style.position = "fixed";
		area.style.opacity = "0";
		document.body.append(area);
		area.select();
		document.execCommand("copy");
		area.remove();
	}
	copied.value = true;
	clearTimeout(timer);
	timer = setTimeout(() => (copied.value = false), 1600);
};

const styles = {
	copied: css({ color: "success.fg", _hover: { color: "success.fg" } }),
	hidden: css({ srOnly: true }),
};
</script>

<template>
	<button
		type="button"
		:class="[button({ size: props.size, variant: 'ghost', iconOnly: props.iconOnly }), copied && styles.copied]"
		:aria-label="props.label ?? 'Copy to clipboard'"
		:title="props.iconOnly ? (copied ? 'Copied' : props.label ?? 'Copy') : undefined"
		:data-copied="copied || undefined"
		@click="copy"
	>
		<Icon :name="copied ? 'check' : 'copy'" :size="props.size === 'sm' ? 15 : 14" />
		<span aria-live="polite" :class="props.iconOnly && styles.hidden">{{ copied ? "Copied" : "Copy" }}</span>
	</button>
</template>
