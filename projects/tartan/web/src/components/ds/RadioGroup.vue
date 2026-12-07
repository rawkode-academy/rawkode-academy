<script setup lang="ts">
/** One of a few options, all visible at once. For more than five, use Select. */
import { RadioGroupItem, RadioGroupRoot } from "reka-ui";
import { css } from "styled-system/css";
import { check } from "styled-system/recipes";
import type { Option } from "./types.ts";

const model = defineModel<string>();
const props = withDefaults(
	defineProps<{ options: Option[]; label?: string; orientation?: "vertical" | "horizontal"; disabled?: boolean; name?: string }>(),
	{ orientation: "vertical" },
);
const styles = check({ shape: "circle" });
const group = css({ display: "flex", gap: "3", "&[data-orientation=vertical]": { flexDirection: "column", gap: "2.5" }, flexWrap: "wrap" });
</script>

<template>
	<RadioGroupRoot v-model="model" :class="group" :orientation="props.orientation" :aria-label="props.label" :disabled="props.disabled" :name="props.name">
		<label v-for="o in props.options" :key="o.value" :class="styles.root" :data-disabled="o.disabled || props.disabled ? '' : undefined">
			<RadioGroupItem :value="o.value" :disabled="o.disabled" :class="styles.control" />
			<span>
				<span :class="styles.label">{{ o.label }}</span>
				<span v-if="o.description" :class="styles.description" style="display: block">{{ o.description }}</span>
			</span>
		</label>
	</RadioGroupRoot>
</template>
