<script setup lang="ts">
/**
 * One property, picked the way Linear does it: its current value is a quiet button, and
 * pressing it opens a small popover with the control its kind calls for (a searchable list for
 * options and people, a field for text, numbers, amounts and links, a date, a Markdown editor
 * for long text). A yes/no property toggles in place. Picking commits the value at once; a
 * text field commits on Enter, and Esc leaves without changing anything.
 *
 * `row` shows the property's title beside its value (a page's aside); `pill` shows only the
 * value, or the title when unset (a composer's row of pickers).
 */
import { computed, nextTick, ref, watch } from "vue";
import { css, cx } from "styled-system/css";
import { signedIn } from "../../lib/account.ts";
import { optionHue } from "../../lib/hue.ts";
import { personLabel } from "../../lib/people.ts";
import {
	formatValue,
	fromMinorUnits,
	isEmpty,
	optionTitle,
	propertyTitle,
	toMinorUnits,
	validateValue,
} from "../../lib/properties.ts";
import type { PropertyDef, PropertyValue } from "../../lib/types.ts";
import { Button, MarkdownEditor, OptionList, Popover } from "../ds";
import PersonDisplay from "../PersonDisplay.vue";
import PersonInput from "../PersonInput.vue";
import Icon, { type IconName } from "../ui/Icon.vue";
import MarkdownView from "./MarkdownView.vue";

const props = defineProps<{
	def: PropertyDef;
	modelValue: PropertyValue | undefined;
	variant?: "row" | "pill";
	readOnly?: boolean;
	/** Saving: the value shows, the button waits. */
	pending?: boolean;
	/** People offered first for a person: the viewer, the author. */
	people?: string[];
}>();
const emit = defineEmits<{ "update:modelValue": [value: PropertyValue] }>();

const open = ref(false);
const error = ref<string | null>(null);
const title = computed(() => propertyTitle(props.def));
const kind = computed(() => props.def.kind);
const empty = computed(() => isEmpty(props.modelValue));

const KIND_ICONS: Record<PropertyDef["kind"], IconName> = {
	shorttext: "text",
	longtext: "text",
	number: "hash",
	date: "calendar",
	boolean: "toggle",
	select: "circle-dashed",
	multiselect: "tag",
	person: "user",
	url: "external",
	money: "money",
};
const icon = computed(() => KIND_ICONS[kind.value] ?? "puzzle");

const commit = (value: PropertyValue) => {
	const problem = validateValue(props.def, value);
	if (problem) {
		error.value = problem;
		return false;
	}
	error.value = null;
	emit("update:modelValue", isEmpty(value) ? null : value);
	return true;
};

// Options and people as the combobox lists them.
const options = computed(() =>
	(props.def.options ?? []).map((value) => ({ value, label: optionTitle(props.def, value), hue: optionHue(props.def, value) })),
);
const selected = computed<string[]>(() => (Array.isArray(props.modelValue) ? props.modelValue : []));
const single = computed<string>(() => (typeof props.modelValue === "string" ? props.modelValue : ""));
const pickOne = (value: string | string[] | undefined) => {
	const next = Array.isArray(value) ? value[0] ?? "" : value ?? "";
	commit(next === single.value ? null : next);
	open.value = false;
};
// A multi-select keeps its list open while options are toggled and saves once it closes.
const multiDraft = ref<string[]>([]);
const pickMany = (value: string | string[] | undefined) => {
	const chosen = Array.isArray(value) ? value : value ? [value] : [];
	// In the property's order, as Issues stores them.
	multiDraft.value = (props.def.options ?? []).filter((o) => chosen.includes(o));
};

// Text, numbers, amounts, links and dates: a field, committed on Enter.
const text = ref("");
const textOf = (value: PropertyValue | undefined): string => {
	if (value === null || value === undefined) return "";
	if (kind.value === "money" && typeof value === "number") return fromMinorUnits(value, props.def.currency ?? "USD");
	return String(value);
};
const parsed = (): PropertyValue => {
	const raw = text.value.trim();
	if (raw === "") return null;
	switch (kind.value) {
		case "number": {
			const n = Number(raw);
			return Number.isFinite(n) ? n : raw;
		}
		case "money":
			return toMinorUnits(raw, props.def.currency ?? "USD") ?? raw;
		case "longtext":
			return text.value;
		default:
			return raw;
	}
};
const commitText = () => {
	if (commit(parsed())) open.value = false;
};

const fieldRef = ref<HTMLInputElement | null>(null);
watch(open, async (now, was) => {
	if (now) {
		error.value = null;
		text.value = textOf(props.modelValue);
		multiDraft.value = [...selected.value];
		await nextTick();
		fieldRef.value?.focus();
		fieldRef.value?.select?.();
	} else if (was && kind.value === "multiselect") {
		const before = selected.value.join("\u0000");
		if (multiDraft.value.join("\u0000") !== before) commit(multiDraft.value.length ? multiDraft.value : null);
	}
});

const toggle = () => {
	if (props.readOnly) return;
	commit(props.modelValue === true ? false : true);
};

const people = computed(() =>
	[...new Set([...(props.people ?? []), signedIn.value?.account].filter((p): p is string => !!p))],
);
const pickPerson = (value: string | null) => {
	commit(value);
	open.value = false;
};

const inputType = computed(() =>
	kind.value === "number" ? "number" : kind.value === "date" ? "date" : kind.value === "url" ? "url" : "text",
);
const placeholder = computed(() =>
	kind.value === "url" ? "https://" : kind.value === "money" ? `Amount in ${props.def.currency ?? "USD"}` : `Set ${title.value.toLowerCase()}`,
);
const shown = computed(() => (kind.value === "person" && typeof props.modelValue === "string" ? personLabel(props.modelValue) : formatValue(props.def, props.modelValue)));

const hueVar = (hue: string) => ({ "--hue": `var(--colors-label-${hue}-solid)` });

const styles = {
	row: css({
		display: "grid",
		gridTemplateColumns: "minmax(0, 7.5rem) minmax(0, 1fr)",
		alignItems: "center",
		gap: "2",
		minH: "8",
	}),
	label: css({ fontSize: "sm", color: "fg.muted", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	trigger: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		minW: 0,
		maxW: "full",
		minH: "8",
		px: "2",
		py: "1",
		borderRadius: "md",
		fontSize: "md",
		color: "fg.default",
		textAlign: "left",
		cursor: "pointer",
		transition: "background-color 120ms",
		_hover: { bg: "bg.subtle" },
		focusRing: "outside",
		"&[data-empty=true]": { color: "fg.subtle" },
		"&[data-read-only=true]": { cursor: "default", _hover: { bg: "transparent" } },
		"&[data-pending=true]": { opacity: 0.7 },
	}),
	pill: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "7",
		px: "2.5",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "full",
		bg: "bg.surface",
		fontSize: "sm",
		color: "fg.default",
		cursor: "pointer",
		whiteSpace: "nowrap",
		maxW: "64",
		overflow: "hidden",
		textOverflow: "ellipsis",
		transition: "border-color 120ms, background-color 120ms",
		_hover: { borderColor: "border.strong", bg: "bg.subtle" },
		focusRing: "outside",
		"&[data-empty=true]": { color: "fg.muted", borderStyle: "dashed" },
	}),
	value: css({ minW: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	// An option: a hue dot and its title, as the issue list shows it.
	option: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "6",
		maxW: "full",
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
		textOverflow: "ellipsis",
		"[data-pill] &": { h: "auto", px: "0", borderWidth: "0", bg: "transparent" },
	}),
	dot: css({ w: "2", h: "2", flexShrink: 0, borderRadius: "full", bg: "var(--hue)" }),
	chips: css({ display: "flex", flexWrap: "wrap", gap: "1", minW: 0 }),
	icon: css({ color: "fg.subtle", flexShrink: 0 }),
	panel: css({ display: "grid", gap: "2", p: "2", minW: "64" }),
	panelHead: css({ fontSize: "xs", fontWeight: "semibold", color: "fg.muted", textTransform: "uppercase", letterSpacing: "0.04em", px: "1" }),
	input: css({
		w: "full",
		h: "9",
		px: "2.5",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		bg: "bg.surface",
		fontSize: "md",
		outline: "none",
		_focus: { borderColor: "accent.solid", boxShadow: "0 0 0 3px token(colors.accent.ring)" },
		"&[aria-invalid=true]": { borderColor: "danger.border" },
	}),
	error: css({ fontSize: "sm", color: "danger.fg", px: "1" }),
	actions: css({ display: "flex", justifyContent: "space-between", gap: "2", alignItems: "center" }),
	hint: css({ fontSize: "xs", color: "fg.subtle", px: "1" }),
	longPreview: css({ fontSize: "md", maxH: "40", overflow: "hidden", maskImage: "linear-gradient(black 70%, transparent)" }),
	switch: css({
		position: "relative",
		w: "8",
		h: "4.5",
		borderRadius: "full",
		bg: "border.strong",
		transition: "background-color 120ms",
		flexShrink: 0,
		"&[data-on=true]": { bg: "accent.solid" },
		"&::after": {
			content: '""',
			position: "absolute",
			top: "0.5",
			left: "0.5",
			w: "3.5",
			h: "3.5",
			borderRadius: "full",
			bg: "bg.surface",
			boxShadow: "xs",
			transition: "transform 120ms",
		},
		"&[data-on=true]::after": { transform: "translateX(0.875rem)", bg: "accent.contrast" },
	}),
};
</script>

<template>
	<div :class="props.variant === 'pill' ? undefined : styles.row" :data-property="props.def.name">
		<span v-if="props.variant !== 'pill'" :class="styles.label" :title="title">{{ title }}</span>

		<!-- Yes or no: toggles in place. -->
		<button
			v-if="kind === 'boolean'"
			type="button"
			role="switch"
			:aria-checked="props.modelValue === true"
			:aria-label="title"
			:disabled="props.readOnly"
			:class="props.variant === 'pill' ? styles.pill : styles.trigger"
			:data-read-only="props.readOnly || undefined"
			:data-pending="props.pending || undefined"
			@click="toggle"
		>
			<span :class="styles.switch" :data-on="props.modelValue === true" aria-hidden="true" />
			<span>{{ props.variant === 'pill' ? title : props.modelValue === true ? "Yes" : props.modelValue === false ? "No" : "Not set" }}</span>
		</button>

		<!-- Read only: the value. -->
		<div v-else-if="props.readOnly" :class="styles.trigger" data-read-only="true" :data-empty="empty">
			<template v-if="empty">—</template>
			<span v-else-if="kind === 'select'" :class="styles.option" :style="hueVar(optionHue(props.def, single))"><span :class="styles.dot" aria-hidden="true" />{{ shown }}</span>
			<span v-else-if="kind === 'multiselect'" :class="styles.chips">
				<span v-for="option in selected" :key="option" :class="styles.option" :style="hueVar(optionHue(props.def, option))"><span :class="styles.dot" aria-hidden="true" />{{ optionTitle(props.def, option) }}</span>
			</span>
			<PersonDisplay v-else-if="kind === 'person'" :did="single" />
			<a v-else-if="kind === 'url'" :href="single" target="_blank" rel="noopener noreferrer" :class="styles.value">{{ single }}</a>
			<div v-else-if="kind === 'longtext'" :class="styles.longPreview"><MarkdownView :source="single" /></div>
			<span v-else :class="styles.value">{{ shown }}</span>
		</div>

		<Popover v-else v-model:open="open" align="start" :width="kind === 'longtext' ? '30rem' : '17.5rem'" :flush="kind === 'select' || kind === 'multiselect'" :label="title">
			<template #trigger>
				<button
					type="button"
					:class="props.variant === 'pill' ? styles.pill : styles.trigger"
					:data-pill="props.variant === 'pill' || undefined"
					:data-empty="empty"
					:data-pending="props.pending || undefined"
					:aria-label="`${title}: ${empty ? 'not set' : shown}`"
					:title="title"
				>
					<template v-if="empty">
						<Icon :name="icon" :size="14" :class="styles.icon" />
						<span :class="styles.value">{{ props.variant === 'pill' ? title : "Empty" }}</span>
					</template>
					<span v-else-if="kind === 'select'" :class="styles.option" :style="hueVar(optionHue(props.def, single))"><span :class="styles.dot" aria-hidden="true" />{{ shown }}</span>
					<span v-else-if="kind === 'multiselect'" :class="styles.chips">
						<span v-for="option in selected" :key="option" :class="styles.option" :style="hueVar(optionHue(props.def, option))"><span :class="styles.dot" aria-hidden="true" />{{ optionTitle(props.def, option) }}</span>
					</span>
					<template v-else>
						<Icon :name="icon" :size="14" :class="styles.icon" />
						<PersonDisplay v-if="kind === 'person'" :did="single" />
						<span v-else :class="styles.value">{{ shown }}</span>
					</template>
				</button>
			</template>

			<div :class="styles.panel" :data-picker="props.def.name">
				<OptionList
					v-if="kind === 'select'"
					:model-value="single"
					:options="options"
					:label="title"
					:placeholder="`${title}…`"
					@update:model-value="pickOne"
					@close="open = false"
				/>
				<OptionList
					v-else-if="kind === 'multiselect'"
					multiple
					:model-value="multiDraft"
					:options="options"
					:label="title"
					:placeholder="`${title}…`"
					@update:model-value="pickMany"
					@close="open = false"
				/>
				<template v-else-if="kind === 'person'">
					<span :class="styles.panelHead">{{ title }}</span>
					<PersonInput :model-value="single || null" :suggestions="people" @update:model-value="pickPerson" />
				</template>
				<template v-else-if="kind === 'longtext'">
					<span :class="styles.panelHead">{{ title }}</span>
					<MarkdownEditor v-model="text" :rows="6" :max-rows="16" :maxlength="props.def.maxLength ?? 20000" :label="title" autofocus @submit="commitText" @cancel="open = false" />
					<p v-if="error" :class="styles.error">{{ error }}</p>
					<div :class="styles.actions">
						<span :class="styles.hint">Ctrl Enter saves</span>
						<Button size="sm" variant="solid" @click="commitText">Save</Button>
					</div>
				</template>
				<template v-else>
					<span :class="styles.panelHead">{{ title }}</span>
					<input
						ref="fieldRef"
						v-model="text"
						:class="styles.input"
						:type="inputType"
						:inputmode="kind === 'money' ? 'decimal' : undefined"
						:min="props.def.min"
						:max="props.def.max"
						:maxlength="kind === 'shorttext' ? props.def.maxLength ?? 200 : undefined"
						:placeholder="placeholder"
						:aria-label="title"
						:aria-invalid="!!error"
						@keydown.enter.prevent="commitText"
						@keydown.esc="open = false"
						@change="kind === 'date' ? commitText() : undefined"
					/>
					<p v-if="error" :class="styles.error">{{ error }}</p>
					<div :class="styles.actions">
						<Button v-if="!empty" size="xs" variant="ghost" @click="commit(null) && (open = false)">Clear</Button>
						<span v-else />
						<span :class="styles.hint">Enter saves · Esc cancels</span>
					</div>
				</template>
			</div>
		</Popover>
	</div>
</template>
