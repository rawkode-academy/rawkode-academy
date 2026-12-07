<script setup lang="ts">
/**
 * Text that becomes a field when pressed: an issue's title, a board's name. Enter (or
 * Mod+Enter when `multiline`) commits, Escape restores the old text, and leaving the field
 * commits unless the text is empty and `required`.
 */
import { nextTick, ref, watch } from "vue";
import { css, cx } from "styled-system/css";

const model = defineModel<string>({ default: "" });
const props = withDefaults(
	defineProps<{
		placeholder?: string;
		/** The element the text shows as: `h1` for a page title. */
		as?: "span" | "div" | "h1" | "h2" | "h3";
		multiline?: boolean;
		required?: boolean;
		disabled?: boolean;
		label: string;
		maxlength?: number;
	}>(),
	{ as: "span" },
);
const emit = defineEmits<{ commit: [value: string]; cancel: [] }>();
const editing = ref(false);
const draft = ref(model.value);
const field = ref<HTMLInputElement | HTMLTextAreaElement>();
watch(model, (v) => {
	if (!editing.value) draft.value = v;
});

const start = async () => {
	if (props.disabled) return;
	draft.value = model.value;
	editing.value = true;
	await nextTick();
	field.value?.focus();
	field.value?.select();
};
const commit = () => {
	if (!editing.value) return;
	const value = draft.value.trim();
	editing.value = false;
	if (props.required && !value) return emit("cancel");
	if (value !== model.value) {
		model.value = value;
		emit("commit", value);
	}
};
const cancel = () => {
	editing.value = false;
	draft.value = model.value;
	emit("cancel");
};
const onKey = (event: KeyboardEvent) => {
	if (event.key === "Escape") {
		event.preventDefault();
		event.stopPropagation();
		cancel();
	} else if (event.key === "Enter" && (!props.multiline || event.metaKey || event.ctrlKey)) {
		event.preventDefault();
		commit();
	}
};

const styles = {
	display: css({
		display: "inline-block",
		maxW: "full",
		mx: "-1.5",
		px: "1.5",
		borderRadius: "md",
		cursor: "text",
		textAlign: "left",
		font: "inherit",
		color: "inherit",
		wordBreak: "break-word",
		transitionProperty: "background-color",
		transitionDuration: "fast",
		focusRing: "outside",
		_hover: { bg: "bg.subtle" },
		"&[aria-disabled=true]": { cursor: "default", _hover: { bg: "transparent" } },
	}),
	placeholder: css({ color: "fg.subtle" }),
	input: css({
		display: "block",
		w: "full",
		mx: "-1.5",
		px: "1.5",
		font: "inherit",
		color: "inherit",
		bg: "bg.surface",
		borderRadius: "md",
		outline: "2px solid token(colors.accent.solid)",
		outlineOffset: "0",
		resize: "none",
		fieldSizing: "content",
	}),
};
</script>

<template>
	<component :is="props.as" :class="css({ m: 0, font: 'inherit', minW: '0' })">
		<textarea
			v-if="editing && props.multiline"
			ref="field"
			v-model="draft"
			:class="styles.input"
			:aria-label="props.label"
			:maxlength="props.maxlength"
			@keydown="onKey"
			@blur="commit"
		/>
		<input
			v-else-if="editing"
			ref="field"
			v-model="draft"
			:class="styles.input"
			:aria-label="props.label"
			:maxlength="props.maxlength"
			@keydown="onKey"
			@blur="commit"
		/>
		<span
			v-else
			role="button"
			:tabindex="props.disabled ? -1 : 0"
			:class="cx(styles.display, !model && styles.placeholder)"
			:aria-label="`${props.label}: ${model || props.placeholder || 'empty'}. Press to edit`"
			:aria-disabled="props.disabled || undefined"
			@click="start"
			@keydown.enter.prevent="start"
			@keydown.space.prevent="start"
		>{{ model || props.placeholder }}</span>
	</component>
</template>
