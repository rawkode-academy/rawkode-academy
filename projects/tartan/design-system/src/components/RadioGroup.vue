<script setup lang="ts">
/** One of a few options, all in view. For more than five, use Select. */
import { computed, useId } from "vue";
import * as machine from "@zag-js/radio-group";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { css } from "@tartan/design-system/css";
import { check, segmented } from "@tartan/design-system/recipes";
import type { Option } from "./types.ts";

const model = defineModel<string>();
const props = withDefaults(
	defineProps<{
		options: Option[];
		label?: string;
		orientation?: "vertical" | "horizontal";
		disabled?: boolean;
		name?: string;
		/** One control with a segment for each option, for short words such as Light and Dark. */
		segmented?: boolean;
	}>(),
	{ orientation: "vertical" },
);
const uid = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `radio-${uid}`,
		value: model.value ?? null,
		onValueChange: ({ value }: { value: string | null }) => (model.value = value ?? undefined),
		orientation: props.segmented ? ("horizontal" as const) : props.orientation,
		disabled: props.disabled,
		name: props.name,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const styles = check({ shape: "circle" });
const bar = segmented();
const group = css({ display: "flex", flexWrap: "wrap", columnGap: "5", rowGap: "2", "&[data-orientation=vertical]": { flexDirection: "column" } });
const part = css({ position: "relative", "&:has(input:focus-visible)": { outline: "2px solid token(colors.focus)", outlineOffset: "2px" } });
const only = (o: Option) => ({ value: o.value, disabled: o.disabled });
</script>

<template>
	<div v-bind="api.getRootProps()" :class="props.segmented ? bar.root : group" :aria-label="props.label">
		<label v-for="o in props.options" :key="o.value" v-bind="api.getItemProps(only(o))" :class="props.segmented ? [bar.item, part] : styles.root">
			<input v-bind="api.getItemHiddenInputProps(only(o))" />
			<span v-if="!props.segmented" v-bind="api.getItemControlProps(only(o))" :class="styles.control" />
			<span v-bind="api.getItemTextProps(only(o))">
				<span :class="props.segmented ? undefined : styles.label">{{ o.label }}</span>
				<span v-if="o.description && !props.segmented" :class="styles.description">{{ o.description }}</span>
			</span>
		</label>
	</div>
</template>
