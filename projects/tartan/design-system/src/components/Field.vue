<script setup lang="ts">
/**
 * A form control with its label, help and error. The default slot receives the ids and state
 * the control needs (`{ id, describedby, invalid, required }`), so any control can be wired:
 *
 *   <Field label="Title" :error="errors.title" v-slot="field">
 *     <Input v-model="title" v-bind="field" />
 *   </Field>
 *
 * The error takes the place of the help while there is one, and is read out when it appears.
 */
import { computed, useId } from "vue";
import { formField } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";

const props = defineProps<{
	label?: string;
	help?: string;
	error?: string | null;
	required?: boolean;
	optional?: boolean;
	id?: string;
	/** Shows `count / max` beside the label. */
	count?: number;
	max?: number;
	/** Visually hide the label (it still names the control). */
	hideLabel?: boolean;
}>();

const uid = useId();
const id = computed(() => props.id ?? `field-${uid}`);
const helpId = computed(() => `${id.value}-help`);
const errorId = computed(() => `${id.value}-error`);
const describedby = computed(
	() => [props.error ? errorId.value : null, props.help && !props.error ? helpId.value : null].filter(Boolean).join(" ") || undefined,
);
const slotProps = computed(() => ({
	id: id.value,
	describedby: describedby.value,
	invalid: Boolean(props.error),
	required: props.required,
}));
const styles = formField();
</script>

<template>
	<div :class="styles.root" :data-invalid="props.error ? '' : undefined">
		<label v-if="props.label || $slots.label" :for="id" :class="[styles.label, props.hideLabel && 'sr-only']">
			<slot name="label">{{ props.label }}</slot>
			<span v-if="props.required" :class="styles.required" aria-hidden="true">*</span>
			<span v-else-if="props.optional" :class="styles.optional">(optional)</span>
			<span v-if="props.max" :class="styles.counter" aria-live="polite">
				{{ (props.count ?? 0).toLocaleString() }} / {{ props.max.toLocaleString() }}
			</span>
		</label>
		<slot v-bind="slotProps" />
		<p v-if="props.error" :id="errorId" :class="styles.error" role="alert">
			<Icon name="alert" :size="14" />{{ props.error }}
		</p>
		<p v-else-if="props.help || $slots.help" :id="helpId" :class="styles.help"><slot name="help">{{ props.help }}</slot></p>
	</div>
</template>
