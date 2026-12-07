<script setup lang="ts">
/** An on/off switch that takes effect at once, beside its label. */
import { useId } from "vue";
import { SwitchRoot } from "reka-ui";
import { css } from "styled-system/css";
import { check, switchControl } from "styled-system/recipes";

const model = defineModel<boolean>({ default: false });
const props = defineProps<{ label?: string; description?: string; disabled?: boolean; id?: string }>();
const uid = useId();
const id = props.id ?? `switch-${uid}`;
const styles = check();
const row = css({ alignItems: "center", gap: "2.5" });
</script>

<template>
	<label :class="[styles.root, row]" :for="id" :data-disabled="props.disabled ? '' : undefined">
		<SwitchRoot :id="id" v-model="model" :class="switchControl()" :disabled="props.disabled" />
		<span v-if="props.label || $slots.default">
			<span :class="styles.label"><slot>{{ props.label }}</slot></span>
			<span v-if="props.description" :class="styles.description" style="display: block">{{ props.description }}</span>
		</span>
	</label>
</template>
