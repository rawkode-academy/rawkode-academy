<script setup lang="ts">
/** Where you write something: about a line, on an issue. Mod+Enter sends it. */
import { ref, useId } from "vue";
import { css } from "@tartan/design-system/css";
import Button from "./Button.vue";
import Textarea from "./Textarea.vue";

const model = defineModel<string>({ default: "" });
const props = withDefaults(
	defineProps<{ label?: string; hideLabel?: boolean; placeholder?: string; submitLabel?: string; loading?: boolean; autofocus?: boolean }>(),
	{ label: "Write a comment", placeholder: "Write a comment", submitLabel: "Comment" },
);
const emit = defineEmits<{ submit: [text: string] }>();
const id = useId();
const missed = ref(false);
const send = () => {
	const text = model.value.trim();
	missed.value = !text;
	if (text) emit("submit", text);
};
const styles = {
	form: css({ display: "grid", gap: "2.5" }),
	label: css({ fontWeight: "semibold" }),
	row: css({ display: "flex", justifyContent: "flex-end", flexWrap: "wrap", gap: "2.5" }),
};
</script>

<template>
	<form :class="styles.form" @submit.prevent="send" @keydown.enter.meta.prevent="send" @keydown.enter.ctrl.prevent="send">
		<label :for="id" :class="props.hideLabel ? 'sr-only' : styles.label">{{ props.label }}</label>
		<Textarea :id="id" v-model="model" :placeholder="props.placeholder" :autofocus="props.autofocus" :invalid="missed && !model.trim()" />
		<div :class="styles.row"><slot name="actions" /><Button type="submit" :loading="props.loading">{{ props.submitLabel }}</Button></div>
	</form>
</template>
