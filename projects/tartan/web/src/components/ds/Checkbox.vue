<script setup lang="ts">
/** A checkbox with its label (and optional description). `indeterminate` for a partial selection. */
import { useId } from "vue";
import { CheckboxIndicator, CheckboxRoot } from "reka-ui";
import { check } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";

const model = defineModel<boolean | "indeterminate">({ default: false });
const props = defineProps<{ label?: string; description?: string; disabled?: boolean; id?: string; name?: string; value?: string }>();
const uid = useId();
const id = props.id ?? `check-${uid}`;
const styles = check({ shape: "box" });
</script>

<template>
	<label :class="styles.root" :for="id" :data-disabled="props.disabled ? '' : undefined">
		<CheckboxRoot :id="id" v-model="model" :class="styles.control" :disabled="props.disabled" :name="props.name" :value="props.value">
			<CheckboxIndicator :class="styles.indicator">
				<Icon :name="model === 'indeterminate' ? 'minus' : 'check'" :size="12" />
			</CheckboxIndicator>
		</CheckboxRoot>
		<span v-if="props.label || $slots.default">
			<span :class="styles.label"><slot>{{ props.label }}</slot></span>
			<span v-if="props.description" :class="styles.description" style="display: block">{{ props.description }}</span>
		</span>
	</label>
</template>
