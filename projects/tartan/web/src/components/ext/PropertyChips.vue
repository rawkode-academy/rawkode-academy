<script setup lang="ts">
/**
 * A compact line of set property values (a query's chips cell, a board card's properties),
 * typed by their definitions. Long text is left out. Select options are coloured by their label
 * hue; other values are neutral.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { chip } from "styled-system/recipes";
import { type LabelHue, optionHue } from "../../lib/hue.ts";
import { formatValue, isEmpty, optionTitle, propertyTitle } from "../../lib/properties.ts";
import type { PropertyDef, PropertyValue } from "../../lib/types.ts";
import PersonDisplay from "../PersonDisplay.vue";

const props = defineProps<{
	defs: PropertyDef[];
	values: Record<string, PropertyValue>;
	/** Properties not to show, such as the board's columns. */
	exclude?: string[];
	limit?: number;
}>();

interface Chip {
	key: string;
	text: string;
	title: string;
	hue: LabelHue | "neutral";
	/** A person's DID, shown by handle after the text. */
	person?: string;
}

const chips = computed<Chip[]>(() => {
	const out: Chip[] = [];
	for (const def of props.defs) {
		if (props.exclude?.includes(def.name) || def.kind === "longtext") continue;
		const value = props.values[def.name];
		if (isEmpty(value)) continue;
		const label = propertyTitle(def);
		if (def.kind === "multiselect" && Array.isArray(value)) {
			for (const option of value) {
				out.push({ key: `${def.name}:${option}`, text: optionTitle(def, option), title: label, hue: optionHue(def, option) });
			}
		} else if (def.kind === "person" && typeof value === "string") {
			out.push({ key: def.name, text: `${label}:`, title: label, hue: "neutral", person: value });
		} else if (def.kind === "boolean") {
			if (value === true) out.push({ key: def.name, text: label, title: label, hue: "neutral" });
		} else if (def.kind === "select" && typeof value === "string") {
			out.push({ key: def.name, text: formatValue(def, value), title: label, hue: optionHue(def, value) });
		} else {
			out.push({ key: def.name, text: `${label}: ${formatValue(def, value)}`, title: label, hue: "neutral" });
		}
	}
	return props.limit ? out.slice(0, props.limit) : out;
});

const row = css({ display: "flex", flexWrap: "wrap", gap: "1" });
</script>

<template>
	<div v-if="chips.length" :class="row">
		<span v-for="c in chips" :key="c.key" :class="chip({ hue: c.hue })" :title="c.title" :data-hue="c.hue">
			{{ c.text }}<template v-if="c.person">&nbsp;<PersonDisplay :did="c.person" /></template>
		</span>
	</div>
</template>
