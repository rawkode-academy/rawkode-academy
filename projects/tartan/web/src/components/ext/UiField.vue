<script setup lang="ts">
/**
 * A form control: `input`, `textarea`, `select` (one value, or a list with `multiple`) or
 * `checkbox`. Inside a form its value lives in the form; alone it keeps its own.
 */
import { computed, inject, reactive, useId } from "vue";
import { css } from "styled-system/css";
import { chip, field, switchControl } from "styled-system/recipes";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { formStateKey } from "../../lib/ui-context.ts";
import { Icon } from "../ds/index.ts";

const props = defineProps<{ node: NodeOf<"input" | "textarea" | "select" | "checkbox"> }>();
const id = useId();
const own = reactive({ values: {} as Record<string, unknown> });
const state = inject(formStateKey, own);
if (state === own) own.values[props.node.name] = props.node.value ?? null;

const value = computed({
	get: () => state.values[props.node.name],
	set: (next: unknown) => (state.values[props.node.name] = next),
});
const text = computed({
	get: () => (typeof value.value === "string" ? value.value : value.value == null ? "" : String(value.value)),
	set: (next: string) => (value.value = next),
});
const selected = computed(() => (Array.isArray(value.value) ? (value.value as string[]) : []));
const toggle = (option: string) => {
	value.value = selected.value.includes(option)
		? selected.value.filter((o) => o !== option)
		: [...selected.value, option];
};
const label = computed(() => props.node.label ?? props.node.name);
const wide = computed(() => props.node.t === "textarea");

const styles = {
	group: css({ display: "grid", gap: "1.5", alignContent: "start", minW: 0 }),
	label: css({ fontSize: "md", fontWeight: "medium" }),
	required: css({ color: "danger.fg", ml: "0.5" }),
	options: css({ display: "flex", flexWrap: "wrap", gap: "1.5" }),
	inline: css({ display: "flex", alignItems: "center", gap: "2", minH: "9" }),
};
</script>

<template>
	<div :class="styles.group" :data-wide="wide || undefined">
		<template v-if="props.node.t === 'checkbox'">
			<span :id="`${id}-label`" :class="styles.label">{{ label }}</span>
			<div :class="styles.inline">
				<button
					:id="id"
					type="button"
					role="switch"
					:class="switchControl()"
					:aria-checked="value === true"
					:aria-labelledby="`${id}-label`"
					@click="value = value !== true"
				/>
				<span>{{ value === true ? "Yes" : "No" }}</span>
			</div>
		</template>
		<template v-else-if="props.node.t === 'select' && props.node.multiple">
			<span :id="`${id}-label`" :class="styles.label">{{ label }}</span>
			<div :class="styles.options" role="group" :aria-labelledby="`${id}-label`">
				<button
					v-for="option in props.node.options"
					:key="option.value"
					type="button"
					:class="chip({ interactive: true, size: 'md' })"
					:aria-pressed="selected.includes(option.value)"
					@click="toggle(option.value)"
				>
					<Icon v-if="selected.includes(option.value)" name="check" :size="12" />
					{{ option.label ?? option.value }}
				</button>
			</div>
		</template>
		<template v-else>
			<label :for="id" :class="styles.label">
				{{ label }}<span v-if="props.node.required" :class="styles.required" aria-hidden="true">*</span>
			</label>
			<textarea
				v-if="props.node.t === 'textarea'"
				:id="id"
				v-model="text"
				:name="props.node.name"
				:class="field({ multiline: true })"
				:required="props.node.required"
				:placeholder="props.node.placeholder"
				rows="4"
			/>
			<select
				v-else-if="props.node.t === 'select'"
				:id="id"
				v-model="text"
				:name="props.node.name"
				:class="field()"
				:required="props.node.required"
			>
				<option v-for="option in props.node.options" :key="option.value" :value="option.value">
					{{ option.label ?? option.value }}
				</option>
			</select>
			<input
				v-else
				:id="id"
				v-model="text"
				:name="props.node.name"
				:type="props.node.inputType === 'account' ? 'text' : props.node.inputType ?? 'text'"
				:class="field()"
				:required="props.node.required"
				:placeholder="props.node.placeholder"
			/>
		</template>
	</div>
</template>
