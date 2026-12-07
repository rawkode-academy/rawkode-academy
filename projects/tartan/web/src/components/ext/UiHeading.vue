<script setup lang="ts">
/**
 * A `heading`, with muted text beside it. With `onSave` (and the right to run it) it is edited
 * in place: press it to type, Enter or leaving the field saves `{…onSave.payload, <name>:
 * <text>}`, Esc leaves it as it was. The new text shows at once; if saving fails it goes back.
 */
import { computed, ref, watch } from "vue";
import { css } from "styled-system/css";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { InlineEdit } from "../ds";

const props = defineProps<{ node: NodeOf<"heading"> }>();
const context = useUiContext();

const level = computed(() => (props.node.level === 3 || props.node.level === 4 ? props.node.level : 2));
const editable = computed(() => !!props.node.onSave && !!props.node.name && context.may(props.node.onSave.id));
/** Text saved here that the document does not show yet. */
const saved = ref<string | null>(null);
const shown = computed(() => saved.value ?? props.node.text);
const draft = ref(shown.value);
watch(() => props.node.text, () => {
	saved.value = null;
	draft.value = props.node.text;
});

const commit = async (value?: string) => {
	const action = props.node.onSave;
	const text = (value ?? draft.value).replace(/\s+/g, " ").trim();
	if (!action || !props.node.name) return;
	if (text === "" || text === shown.value) {
		draft.value = shown.value;
		return;
	}
	saved.value = text;
	const release = context.hold();
	try {
		await context.run(action, { ...action.payload, [props.node.name]: text });
	} catch {
		saved.value = null;
		draft.value = props.node.text;
	} finally {
		release();
	}
};

const styles = {
	row: css({ display: "flex", alignItems: "baseline", gap: "2", flexWrap: "wrap", minW: 0, flex: 1 }),
	h2: css({ fontSize: { base: "xl", md: "2xl" }, fontWeight: "semibold", letterSpacing: "-0.02em", lineHeight: "snug", textWrap: "balance" }),
	// An entity's own title, edited in place: the page's largest text.
	title: css({ fontSize: { base: "2xl", md: "3xl" }, fontWeight: "semibold", letterSpacing: "-0.022em", lineHeight: "tight", textWrap: "balance" }),
	h3: css({ fontSize: "lg", fontWeight: "semibold" }),
	h4: css({ fontSize: "md", fontWeight: "semibold", color: "fg.muted" }),
	// Inline, so a long title wraps with the subtitle after its last word.
	editRow: css({ display: "block", minW: 0, flex: 1 }),
	edit: css({ display: "inline !important" }),
	editSubtitle: css({ ml: "2", whiteSpace: "nowrap" }),
	subtitle: css({ color: "fg.subtle", fontSize: "md", fontWeight: "normal", letterSpacing: "normal", "&[data-level='2']": { fontSize: { base: "lg", md: "xl" } } }),
	titleSubtitle: css({ fontSize: { base: "xl !important", md: "2xl !important" }, fontWeight: "normal" }),
};
</script>

<template>
	<div v-if="editable" :class="styles.editRow" data-editable-heading>
		<InlineEdit
			v-model="draft"
			:as="level === 2 ? 'h2' : 'h3'"
			:class="[level === 2 ? styles.title : styles[`h${level}`], styles.edit]"
			:maxlength="props.node.maxLength"
			:label="`Edit ${props.node.name}`"
			@commit="commit"
		/>
		<span v-if="props.node.subtitle" :class="[styles.subtitle, styles.editSubtitle, level === 2 && styles.titleSubtitle]" :data-level="level">{{ props.node.subtitle }}</span>
	</div>
	<div v-else-if="props.node.subtitle" :class="styles.row">
		<component :is="`h${level}`" :class="styles[`h${level}`]">{{ shown }}</component>
		<span :class="styles.subtitle" :data-level="level">{{ props.node.subtitle }}</span>
	</div>
	<component :is="`h${level}`" v-else :class="styles[`h${level}`]">{{ shown }}</component>
</template>
