<script setup lang="ts">
/**
 * A single-line text input. Takes Field's slot props (`id`, `describedby`, `invalid`,
 * `required`) directly; an icon or a slot can sit at either end.
 */
import { ref } from "vue";
import { css, cx } from "@tartan/design-system/css";
import { field } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import type { IconName } from "./types.ts";

const model = defineModel<string>({ default: "" });
const props = withDefaults(
	defineProps<{
		id?: string;
		type?: "text" | "search" | "email" | "url" | "password" | "number" | "tel";
		placeholder?: string;
		describedby?: string;
		invalid?: boolean;
		required?: boolean;
		disabled?: boolean;
		readonly?: boolean;
		size?: "sm" | "md";
		mono?: boolean;
		icon?: IconName;
		maxlength?: number;
		autocomplete?: string;
		autofocus?: boolean;
		name?: string;
		/** Names the field when no Field label does. */
		label?: string;
	}>(),
	{ type: "text", size: "md" },
);
const input = ref<HTMLInputElement>();
defineExpose({ focus: () => input.value?.focus(), select: () => input.value?.select(), el: input });

const styles = {
	wrap: css({ position: "relative", display: "flex", alignItems: "center", w: "full" }),
	icon: css({ position: "absolute", left: "3", color: "fg.muted", pointerEvents: "none" }),
	withIcon: css({ pl: "9" }),
	end: css({ position: "absolute", right: "1.5", display: "flex", alignItems: "center", gap: "1" }),
	withEnd: css({ pr: "10" }),
};
</script>

<template>
	<div :class="styles.wrap">
		<Icon v-if="props.icon" :name="props.icon" :class="styles.icon" />
		<input
			:id="props.id"
			ref="input"
			v-model="model"
			:class="cx(field({ size: props.size, mono: props.mono }), props.icon && styles.withIcon, $slots.end && styles.withEnd)"
			:type="props.type"
			:name="props.name"
			:aria-label="props.label"
			:placeholder="props.placeholder"
			:aria-describedby="props.describedby"
			:aria-invalid="props.invalid || undefined"
			:required="props.required"
			:disabled="props.disabled"
			:readonly="props.readonly"
			:maxlength="props.maxlength"
			:autocomplete="props.autocomplete"
			:autofocus="props.autofocus"
		/>
		<span v-if="$slots.end" :class="styles.end"><slot name="end" /></span>
	</div>
</template>
