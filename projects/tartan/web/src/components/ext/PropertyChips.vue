<script setup lang="ts">
/**
 * A compact line of set property values (a query's chips cell, a board card's properties),
 * typed by their definitions, the way Linear shows them: a quiet rounded chip with a hue dot
 * for an option, or the kind's icon for any other value. The property's name stays in the
 * chip for screen readers and in its tooltip, not on screen. Long text is left out. With
 * `avatars`, people are left out too: the caller shows them as avatars.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { type LabelHue, optionHue } from "../../lib/hue.ts";
import { formatValue, isEmpty, optionTitle, propertyTitle } from "../../lib/properties.ts";
import type { PropertyDef, PropertyValue } from "../../lib/types.ts";
import PersonDisplay from "../PersonDisplay.vue";
import Icon, { type IconName } from "../ui/Icon.vue";

const props = defineProps<{
	defs: PropertyDef[];
	values: Record<string, PropertyValue>;
	/** Properties not to show, such as the board's columns. */
	exclude?: string[];
	limit?: number;
	/** Leave people out: the caller shows them as avatars. */
	avatars?: boolean;
	/** Keep to one line, hiding what does not fit (a list row on a wide screen). */
	nowrap?: boolean;
}>();

const KIND_ICONS: Partial<Record<PropertyDef["kind"], IconName>> = {
	shorttext: "text",
	number: "hash",
	date: "calendar",
	boolean: "alert",
	person: "user",
	url: "external",
	money: "money",
};

interface Chip {
	key: string;
	/** The property's name, said before the value (hidden on screen). */
	label?: string;
	text: string;
	title: string;
	hue: LabelHue | "neutral";
	icon?: IconName;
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
		const icon = KIND_ICONS[def.kind];
		if (def.kind === "multiselect" && Array.isArray(value)) {
			for (const option of value) {
				const text = optionTitle(def, option);
				out.push({ key: `${def.name}:${option}`, text, title: `${label}: ${text}`, hue: optionHue(def, option) });
			}
		} else if (def.kind === "person" && typeof value === "string") {
			if (props.avatars) continue;
			out.push({ key: def.name, label: `${label}: `, text: "", title: label, hue: "neutral", icon, person: value });
		} else if (def.kind === "boolean") {
			if (value === true) out.push({ key: def.name, text: label, title: label, hue: "neutral", icon });
		} else if (def.kind === "select" && typeof value === "string") {
			const text = formatValue(def, value);
			out.push({ key: def.name, text, title: `${label}: ${text}`, hue: optionHue(def, value) });
		} else {
			const text = formatValue(def, value);
			out.push({ key: def.name, label: `${label}: `, text, title: `${label}: ${text}`, hue: "neutral", icon });
		}
	}
	return props.limit ? out.slice(0, props.limit) : out;
});

const styles = {
	row: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "center",
		gap: "1.5",
		minW: 0,
		// One line: chips that do not fit wrap out of sight, whole.
		"&[data-nowrap=true]": { h: "6", overflow: "hidden", justifyContent: "flex-end" },
	}),
	chip: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "6",
		maxW: "56",
		px: "2",
		borderRadius: "full",
		borderWidth: "1px",
		borderColor: "border.default",
		bg: "bg.surface",
		color: "fg.default",
		fontSize: "sm",
		fontWeight: "medium",
		whiteSpace: "nowrap",
		overflow: "hidden",
		"[data-board-card] &": { bg: "bg.raised" },
	}),
	dot: css({ w: "2", h: "2", flexShrink: 0, borderRadius: "full", bg: "var(--hue)" }),
	icon: css({ flexShrink: 0, color: "fg.subtle" }),
	text: css({ overflow: "hidden", textOverflow: "ellipsis", minW: 0 }),
};
</script>

<template>
	<div v-if="chips.length" :class="styles.row" :data-nowrap="props.nowrap || undefined">
		<span
			v-for="c in chips"
			:key="c.key"
			:class="styles.chip"
			:title="c.title"
			:data-hue="c.hue"
			:style="c.hue === 'neutral' ? undefined : { '--hue': `var(--colors-label-${c.hue}-solid)` }"
		>
			<span v-if="c.hue !== 'neutral'" :class="styles.dot" aria-hidden="true" />
			<Icon v-else-if="c.icon" :name="c.icon" :size="12" :class="styles.icon" />
			<span v-if="c.label" class="sr-only">{{ c.label }}</span>
			<span :class="styles.text">{{ c.text }}<PersonDisplay v-if="c.person" :did="c.person" /></span>
		</span>
	</div>
</template>
