<script setup lang="ts">
/**
 * Writing Markdown: a toolbar and the usual shortcuts (Mod+B bold, Mod+I italic, Mod+E code,
 * Mod+K link, Mod+Shift+7/8/9 lists), lists that continue on Enter, a URL pasted over text
 * making a link, and a Preview tab. Mod+Enter emits `submit`, Escape emits `cancel`. The
 * text area grows with its content. Takes Field's slot props.
 */
import { computed, nextTick, ref, watch } from "vue";
import { TabsList, TabsRoot, TabsTrigger } from "reka-ui";
import { css, cx } from "styled-system/css";
import { tabs as tabsRecipe } from "styled-system/recipes";
import { applyFormat, continueList, pasteLink, type Format, type TextState } from "../../lib/markdown-format.ts";
import MarkdownView from "../issues/MarkdownView.vue";
import { IconButton } from "@tartan/design-system";
import type { IconName } from "@tartan/design-system";

const model = defineModel<string>({ default: "" });
const props = withDefaults(
	defineProps<{
		id?: string;
		placeholder?: string;
		describedby?: string;
		invalid?: boolean;
		required?: boolean;
		disabled?: boolean;
		maxlength?: number;
		/** Rows shown before it grows. */
		rows?: number;
		maxRows?: number;
		label?: string;
		autofocus?: boolean;
	}>(),
	{ rows: 5, maxRows: 24, placeholder: "Write in Markdown…" },
);
const emit = defineEmits<{ submit: []; cancel: [] }>();

const tab = ref<"write" | "preview">("write");
const area = ref<HTMLTextAreaElement>();
defineExpose({ focus: () => area.value?.focus() });

const TOOLS: ({ format: Format; icon: IconName; label: string; keys?: string[] } | null)[] = [
	{ format: "heading", icon: "heading", label: "Heading" },
	{ format: "bold", icon: "bold", label: "Bold", keys: ["Mod", "B"] },
	{ format: "italic", icon: "italic", label: "Italic", keys: ["Mod", "I"] },
	{ format: "strike", icon: "strikethrough", label: "Strikethrough", keys: ["Mod", "Shift", "X"] },
	null,
	{ format: "code", icon: "code", label: "Code", keys: ["Mod", "E"] },
	{ format: "link", icon: "link", label: "Link", keys: ["Mod", "K"] },
	{ format: "quote", icon: "quote", label: "Quote", keys: ["Mod", "Shift", "."] },
	null,
	{ format: "bullet", icon: "list", label: "Bulleted list", keys: ["Mod", "Shift", "8"] },
	{ format: "ordered", icon: "list-ordered", label: "Numbered list", keys: ["Mod", "Shift", "7"] },
	{ format: "task", icon: "list-task", label: "Task list", keys: ["Mod", "Shift", "9"] },
];
const SHORTCUTS: Record<string, Format> = {
	b: "bold",
	i: "italic",
	e: "code",
	k: "link",
	"shift+x": "strike",
	"shift+.": "quote",
	"shift+>": "quote",
	"shift+8": "bullet",
	"shift+*": "bullet",
	"shift+7": "ordered",
	"shift+&": "ordered",
	"shift+9": "task",
	"shift+(": "task",
};

const state = (): TextState => ({
	text: model.value,
	start: area.value?.selectionStart ?? model.value.length,
	end: area.value?.selectionEnd ?? model.value.length,
});
const commit = async (next: TextState) => {
	model.value = next.text;
	await nextTick();
	area.value?.focus();
	area.value?.setSelectionRange(next.start, next.end);
};
const format = (f: Format) => {
	if (props.disabled) return;
	if (tab.value !== "write") tab.value = "write";
	void nextTick(() => commit(applyFormat(state(), f)));
};

const onKeydown = (event: KeyboardEvent) => {
	const mod = event.metaKey || event.ctrlKey;
	if (mod && event.key === "Enter") {
		event.preventDefault();
		emit("submit");
		return;
	}
	if (event.key === "Escape") {
		emit("cancel");
		return;
	}
	if (mod && !event.altKey) {
		const key = (event.shiftKey ? "shift+" : "") + event.key.toLowerCase();
		const f = SHORTCUTS[key];
		if (f) {
			event.preventDefault();
			void commit(applyFormat(state(), f));
		}
		return;
	}
	if (event.key === "Enter" && !event.shiftKey && !event.isComposing) {
		const next = continueList(state());
		if (next) {
			event.preventDefault();
			void commit(next);
		}
	}
};
const onPaste = (event: ClipboardEvent) => {
	const next = pasteLink(state(), event.clipboardData?.getData("text/plain") ?? "");
	if (next) {
		event.preventDefault();
		void commit(next);
	}
};

const grow = () => {
	const el = area.value;
	if (!el) return;
	const line = parseFloat(getComputedStyle(el).lineHeight) || 22;
	el.style.height = "auto";
	const min = line * props.rows + 24;
	el.style.height = `${Math.min(Math.max(el.scrollHeight + 2, min), line * props.maxRows + 24)}px`;
};
watch([model, tab], () => nextTick(grow), { immediate: true });

const tabStyles = tabsRecipe({ size: "sm" });
const styles = {
	root: css({
		display: "flex",
		flexDirection: "column",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		bg: "bg.surface",
		transitionProperty: "border-color, box-shadow",
		transitionDuration: "fast",
		_hover: { borderColor: "border.strong" },
		_focusWithin: { borderColor: "accent.solid", boxShadow: "0 0 0 3px token(colors.accent.ring)", _hover: { borderColor: "accent.solid" } },
		"&[data-invalid]": { borderColor: "danger.solid" },
		"&[data-disabled]": { opacity: 0.6 },
	}),
	bar: css({ display: "flex", alignItems: "flex-end", gap: "2", pr: "1.5", borderBottomWidth: "1px", borderColor: "border.default", bg: "bg.subtle", borderTopRadius: "md", flexWrap: "wrap" }),
	tabList: css({ boxShadow: "none !important" }),
	tools: css({ display: "flex", alignItems: "center", gap: "0.5", ml: "auto", py: "1", flexWrap: "wrap" }),
	divider: css({ w: "1px", h: "4", bg: "border.default", mx: "1" }),
	area: css({
		display: "block",
		w: "full",
		p: "3",
		bg: "transparent",
		color: "fg.default",
		fontSize: "md",
		lineHeight: "22px",
		resize: "none",
		border: "none",
		outline: "none",
		_placeholder: { color: "fg.subtle" },
	}),
	preview: css({ p: "3", minH: "24" }),
	footer: css({ display: "flex", alignItems: "center", gap: "3", px: "3", py: "1.5", borderTopWidth: "1px", borderColor: "border.default", fontSize: "sm", color: "fg.subtle" }),
	count: css({ ml: "auto", fontVariantNumeric: "tabular-nums", "&[data-over]": { color: "danger.fg" } }),
	link: css({ color: "fg.muted", textDecoration: "underline", textUnderlineOffset: "2px", _hover: { color: "fg.default" } }),
};
const near = computed(() => props.maxlength !== undefined && model.value.length > props.maxlength * 0.8);
</script>

<template>
	<div :class="styles.root" :data-invalid="props.invalid ? '' : undefined" :data-disabled="props.disabled ? '' : undefined">
		<TabsRoot v-model="tab" :class="styles.bar" activation-mode="automatic">
			<TabsList :class="cx(tabStyles.list, styles.tabList)" :aria-label="props.label ? `${props.label} editor` : 'Markdown editor'">
				<TabsTrigger value="write" :class="tabStyles.tab">Write</TabsTrigger>
				<TabsTrigger value="preview" :class="tabStyles.tab">Preview</TabsTrigger>
			</TabsList>
			<div v-if="tab === 'write'" :class="styles.tools" role="toolbar" aria-label="Formatting" :aria-controls="props.id">
				<template v-for="(t, i) in TOOLS" :key="i">
					<span v-if="!t" :class="styles.divider" aria-hidden="true" />
					<IconButton v-else :icon="t.icon" :label="t.label" :shortcut="t.keys" size="xs" :disabled="props.disabled" @mousedown.prevent @click="format(t.format)" />
				</template>
			</div>
		</TabsRoot>
		<textarea
			v-show="tab === 'write'"
			:id="props.id"
			ref="area"
			v-model="model"
			:class="styles.area"
			:placeholder="props.placeholder"
			:maxlength="props.maxlength"
			:rows="props.rows"
			:required="props.required"
			:disabled="props.disabled"
			:autofocus="props.autofocus"
			:aria-label="props.label"
			:aria-invalid="props.invalid || undefined"
			:aria-describedby="props.describedby"
			@keydown="onKeydown"
			@paste="onPaste"
		/>
		<div v-if="tab === 'preview'" :class="styles.preview">
			<MarkdownView :source="model" empty="Nothing to preview." />
		</div>
		<div :class="styles.footer">
			<span>Markdown supported</span>
			<slot name="footer" />
			<span v-if="near" :class="styles.count" :data-over="model.length >= (props.maxlength ?? Infinity) ? '' : undefined">
				{{ model.length.toLocaleString() }} / {{ props.maxlength!.toLocaleString() }}
			</span>
		</div>
	</div>
</template>
