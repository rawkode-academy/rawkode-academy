<script setup lang="ts">
/**
 * A `compose` node: writing a new entity (an issue) in one quick sheet. The title is a large
 * borderless field that has focus at once, the description a Markdown editor with a toolbar
 * and preview, and the properties a row of pills, each picked in a popover. Ctrl or Cmd +
 * Enter submits from anywhere in it. With "Create more" on, a submit keeps the sheet open and
 * empty for the next one instead of going to what was made.
 */
import { computed, nextTick, onMounted, reactive, ref, watch } from "vue";
import { css } from "styled-system/css";
import { composePayload, draftProblem, emptyDraft } from "../../lib/compose.ts";
import type { NodeOf, PropertyValue } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { Button, Kbd, MarkdownEditor, Switch } from "../ds";
import PropertyPicker from "../issues/PropertyPicker.vue";

const props = defineProps<{ node: NodeOf<"compose"> }>();
const context = useUiContext();

const draft = reactive(emptyDraft(props.node));
const more = ref(false);
const saving = ref(false);
const tried = ref(false);
const titleRef = ref<HTMLTextAreaElement | null>(null);

const allowed = computed(() => context.may(props.node.submit.action.id));
const problem = computed(() => draftProblem(props.node, draft));
const defs = computed(() => props.node.defs ?? []);

const focusTitle = () => void nextTick(() => titleRef.value?.focus());
onMounted(focusTitle);

// Typing in the title never makes a new line: Enter moves on to the description.
const onTitleKey = (event: KeyboardEvent) => {
	if (event.key === "Enter" && !event.ctrlKey && !event.metaKey) {
		event.preventDefault();
		(event.currentTarget as HTMLElement).closest("[data-compose]")?.querySelector<HTMLElement>("textarea:not([data-compose-title])")?.focus();
	}
};
const fitTitle = () => {
	const el = titleRef.value;
	if (!el) return;
	el.style.height = "auto";
	el.style.height = `${el.scrollHeight}px`;
};
watch(() => draft.title, () => void nextTick(fitTitle));

const reset = () => {
	Object.assign(draft, emptyDraft(props.node));
	tried.value = false;
	focusTitle();
};

const submit = async () => {
	tried.value = true;
	if (problem.value || saving.value || !allowed.value) return;
	saving.value = true;
	try {
		await context.run(props.node.submit.action, composePayload(props.node, draft), { follow: !more.value });
		if (more.value) reset();
	} catch {
		// Shown as a toast; the draft stays.
	} finally {
		saving.value = false;
	}
};
const onKeydown = (event: KeyboardEvent) => {
	if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
		event.preventDefault();
		void submit();
	}
};
const setValue = (name: string, value: PropertyValue) => {
	draft.values[name] = value;
};

const styles = {
	root: css({
		display: "grid",
		gap: "4",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "sm",
		p: { base: "4", md: "5" },
		"[data-page-dialog] &": { borderWidth: 0, boxShadow: "none", p: 0, bg: "transparent" },
	}),
	title: css({
		w: "full",
		resize: "none",
		overflow: "hidden",
		border: "none",
		outline: "none",
		bg: "transparent",
		fontSize: { base: "xl", md: "2xl" },
		fontWeight: "semibold",
		letterSpacing: "-0.015em",
		lineHeight: "snug",
		color: "fg.default",
		p: 0,
		_placeholder: { color: "fg.subtle" },
	}),
	pills: css({ display: "flex", flexWrap: "wrap", gap: "1.5", alignItems: "center" }),
	footer: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		flexWrap: "wrap",
		pt: "3",
		borderTopWidth: "1px",
		borderColor: "border.default",
	}),
	spacer: css({ flex: 1 }),
	hint: css({ display: { base: "none", sm: "inline-flex" }, alignItems: "center", gap: "1", fontSize: "sm", color: "fg.subtle" }),
	problem: css({ fontSize: "sm", color: "danger.fg" }),
};
</script>

<template>
	<form :class="styles.root" data-compose novalidate @submit.prevent="submit" @keydown="onKeydown">
		<textarea
			ref="titleRef"
			v-model="draft.title"
			:class="styles.title"
			rows="1"
			:placeholder="props.node.title.placeholder ?? 'Title'"
			:maxlength="props.node.title.maxLength"
			aria-label="Title"
			required
			data-compose-title
			@keydown="onTitleKey"
		/>
		<MarkdownEditor
			v-if="props.node.body"
			v-model="draft.body"
			:placeholder="props.node.body.placeholder ?? 'Add a description…'"
			:maxlength="props.node.body.maxLength"
			label="Description"
			:rows="6"
			:max-rows="20"
		/>
		<div v-if="defs.length" :class="styles.pills" role="group" aria-label="Properties">
			<PropertyPicker
				v-for="def in defs"
				:key="def.name"
				:def="def"
				:model-value="draft.values[def.name]"
				variant="pill"
				@update:model-value="setValue(def.name, $event)"
			/>
		</div>
		<div :class="styles.footer">
			<Switch v-if="props.node.more" v-model="more" :label="props.node.more" />
			<span :class="styles.spacer" />
			<span v-if="tried && problem" :class="styles.problem" role="alert">{{ problem }}</span>
			<span v-else :class="styles.hint"><Kbd :keys="['Ctrl', 'Enter']" /> to submit</span>
			<Button type="submit" variant="solid" :loading="saving" :disabled="!allowed">
				{{ props.node.submit.text }}
			</Button>
		</div>
	</form>
</template>
