<script setup lang="ts">
/** A multi-line text input that grows with its content up to `maxRows`. */
import { nextTick, onMounted, ref, watch } from "vue";
import { field } from "@tartan/design-system/recipes";

const model = defineModel<string>({ default: "" });
const props = withDefaults(
	defineProps<{
		id?: string;
		placeholder?: string;
		describedby?: string;
		invalid?: boolean;
		required?: boolean;
		disabled?: boolean;
		rows?: number;
		maxRows?: number;
		maxlength?: number;
		mono?: boolean;
		autogrow?: boolean;
		autofocus?: boolean;
		/** Names the field when no Field label does. */
		label?: string;
	}>(),
	{ rows: 3, maxRows: 20, autogrow: true },
);
const area = ref<HTMLTextAreaElement>();
defineExpose({ focus: () => area.value?.focus(), el: area });

const grow = () => {
	const el = area.value;
	if (!el || !props.autogrow) return;
	const line = parseFloat(getComputedStyle(el).lineHeight) || 20;
	el.style.height = "auto";
	el.style.height = `${Math.min(el.scrollHeight + 2, line * props.maxRows + 18)}px`;
};
watch(model, () => nextTick(grow));
onMounted(grow);
</script>

<template>
	<textarea
		:id="props.id"
		ref="area"
		v-model="model"
		:class="field({ multiline: true, mono: props.mono })"
		:rows="props.rows"
		:autofocus="props.autofocus"
		:aria-label="props.label"
		:placeholder="props.placeholder"
		:aria-describedby="props.describedby"
		:aria-invalid="props.invalid || undefined"
		:required="props.required"
		:disabled="props.disabled"
		:maxlength="props.maxlength"
	/>
</template>
