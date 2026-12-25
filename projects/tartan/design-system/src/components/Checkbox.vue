<script setup lang="ts">
/** A checkbox and its label. `"indeterminate"` when only some of what it stands for is on. */
import { computed, useId } from "vue";
import * as machine from "@zag-js/checkbox";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { check } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";

const model = defineModel<boolean | "indeterminate">({ default: false });
const props = defineProps<{ label?: string; description?: string; disabled?: boolean; invalid?: boolean; required?: boolean; id?: string; name?: string; value?: string }>();
const uid = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `check-${uid}`,
		ids: { hiddenInput: props.id ?? `check-${uid}-input` },
		checked: model.value,
		onCheckedChange: ({ checked }: { checked: boolean | "indeterminate" }) => (model.value = checked),
		disabled: props.disabled,
		invalid: props.invalid,
		required: props.required,
		name: props.name,
		value: props.value,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const styles = check({ shape: "box" });
</script>

<template>
	<label v-bind="api.getRootProps()" :class="styles.root">
		<input v-bind="api.getHiddenInputProps()" />
		<span v-bind="api.getControlProps()" :class="styles.control">
			<span v-bind="api.getIndicatorProps()" :class="styles.indicator"><Icon :name="api.indeterminate ? 'minus' : 'check'" :size="13" /></span>
		</span>
		<span v-if="props.label || $slots.default" v-bind="api.getLabelProps()">
			<span :class="styles.label"><slot>{{ props.label }}</slot></span>
			<span v-if="props.description" :class="styles.description">{{ props.description }}</span>
		</span>
	</label>
</template>
