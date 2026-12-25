<script setup lang="ts">
/** A setting that is on or off and takes effect at once. */
import { computed, useId } from "vue";
import * as machine from "@zag-js/switch";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { css } from "@tartan/design-system/css";
import { check, switchControl } from "@tartan/design-system/recipes";

const model = defineModel<boolean>({ default: false });
const props = defineProps<{ label?: string; description?: string; disabled?: boolean; id?: string; name?: string }>();
const uid = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `switch-${uid}`,
		ids: { hiddenInput: props.id ?? `switch-${uid}-input` },
		checked: model.value,
		onCheckedChange: ({ checked }: { checked: boolean }) => (model.value = checked),
		disabled: props.disabled,
		name: props.name,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const styles = check();
const track = css({ mt: "0.5" });
</script>

<template>
	<label v-bind="api.getRootProps()" :class="styles.root">
		<input v-bind="api.getHiddenInputProps()" />
		<span v-bind="api.getControlProps()" :class="[switchControl(), track]" />
		<span v-if="props.label || $slots.default" v-bind="api.getLabelProps()">
			<span :class="styles.label"><slot>{{ props.label }}</slot></span>
			<span v-if="props.description" :class="styles.description">{{ props.description }}</span>
		</span>
	</label>
</template>
