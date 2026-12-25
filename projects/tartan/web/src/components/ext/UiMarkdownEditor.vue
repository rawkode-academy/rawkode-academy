<script setup lang="ts">
/**
 * A `markdownEditor`. As a `document` (the default) it is the Markdown rendered, edited in
 * place by those who may run its `onSave`: press the text (or Edit) to write, Ctrl or Cmd +
 * Enter or Save to post `{…onSave.payload, <name>: <text>}`, Esc to leave it as it was. The
 * saved text shows at once and background refreshes wait while it is being edited. As a
 * `composer` it is always an editor for something new (a comment), which empties once posted.
 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { css } from "styled-system/css";
import { signedIn } from "../../lib/account.ts";
import { avatarName } from "../../lib/people.ts";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { Avatar, Button, Kbd, MarkdownEditor } from "../ds";
import MarkdownView from "../issues/MarkdownView.vue";
import { Icon } from "../ds/index.ts";

const props = defineProps<{ node: NodeOf<"markdownEditor"> }>();
const context = useUiContext();

const composer = computed(() => props.node.variant === "composer");
const editable = computed(() => !props.node.readOnly && !!props.node.onSave && context.may(props.node.onSave.id));
const editing = ref(false);
const draft = ref(composer.value ? "" : props.node.value);
/** Text saved here that the document does not show yet. */
const saved = ref<string | null>(null);
const saving = ref(false);
const shown = computed(() => saved.value ?? props.node.value);
let release: (() => void) | undefined;

watch(() => props.node.value, (value) => {
	saved.value = null;
	if (!editing.value && !composer.value) draft.value = value;
});
// A composer holds refreshes while something is written in it.
const busy = computed(() => editing.value || (composer.value && draft.value.trim() !== ""));
watch(busy, (on) => {
	if (on && !release) release = context.hold();
	if (!on) {
		release?.();
		release = undefined;
	}
});
onBeforeUnmount(() => release?.());

const start = (event?: MouseEvent) => {
	if (!editable.value || editing.value) return;
	// A link in the text is followed, not edited.
	if (event && (event.target as HTMLElement | null)?.closest("a, button, input")) return;
	draft.value = shown.value;
	editing.value = true;
};
const cancel = () => {
	editing.value = false;
	draft.value = shown.value;
};
const save = async () => {
	const action = props.node.onSave;
	if (!action || saving.value) return;
	const text = draft.value;
	if (composer.value && text.trim() === "") return;
	if (!composer.value && text === shown.value) {
		editing.value = false;
		return;
	}
	saving.value = true;
	if (!composer.value) {
		saved.value = text;
		editing.value = false;
	}
	try {
		await context.run(action, { ...action.payload, [props.node.name]: text });
		if (composer.value) draft.value = "";
	} catch {
		// Shown as a toast; the text comes back to the editor.
		if (!composer.value) {
			saved.value = null;
			draft.value = text;
			editing.value = true;
		}
	} finally {
		saving.value = false;
	}
};

const me = computed(() => signedIn.value?.account ?? "");
const label = computed(() => props.node.label ?? props.node.name);

const styles = {
	doc: css({
		position: "relative",
		borderRadius: "lg",
		mx: "-3",
		px: "3",
		py: "2",
		transition: "background-color 120ms, box-shadow 120ms",
		"&[data-editable=true]": {
			cursor: "text",
			_hover: { bg: "bg.subtle" },
			"&:hover [data-edit-button]": { opacity: 1 },
		},
	}),
	editButton: css({ position: "absolute", top: "1.5", right: "1.5", opacity: 0, transition: "opacity 120ms", _focusVisible: { opacity: 1 } }),
	placeholder: css({ color: "fg.subtle", fontStyle: "italic" }),
	editor: css({ display: "grid", gap: "2" }),
	actions: css({ display: "flex", alignItems: "center", gap: "2", justifyContent: "flex-end", flexWrap: "wrap" }),
	hint: css({ mr: "auto", display: "inline-flex", alignItems: "center", gap: "1", fontSize: "sm", color: "fg.subtle" }),
	composer: css({ display: "grid", gridTemplateColumns: "auto minmax(0, 1fr)", gap: "3", alignItems: "start" }),
	composerBox: css({ display: "grid", gap: "2" }),
};
</script>

<template>
	<div v-if="composer && editable" :class="styles.composer" data-composer>
		<Avatar :name="signedIn?.name?.trim() || (me ? avatarName(me) : '?')" size="md" />
		<div :class="styles.composerBox">
			<MarkdownEditor
				v-model="draft"
				:label="label"
				:placeholder="props.node.placeholder ?? 'Write something…'"
				:maxlength="props.node.maxLength"
				:rows="3"
				:max-rows="20"
				@submit="save"
			/>
			<div :class="styles.actions">
				<span :class="styles.hint"><Kbd :keys="['Ctrl', 'Enter']" /> to send</span>
				<Button variant="solid" size="sm" :loading="saving" :disabled="draft.trim() === ''" @click="save">
					{{ props.node.submitText ?? "Save" }}
				</Button>
			</div>
		</div>
	</div>
	<template v-else-if="!composer">
		<div v-if="editing" :class="styles.editor" :aria-label="label">
			<MarkdownEditor
				v-model="draft"
				:label="label"
				:placeholder="props.node.placeholder ?? 'Write in Markdown…'"
				:maxlength="props.node.maxLength"
				:rows="8"
				:max-rows="30"
				autofocus
				@submit="save"
				@cancel="cancel"
			/>
			<div :class="styles.actions">
				<span :class="styles.hint"><Kbd :keys="['Ctrl', 'Enter']" /> saves · <Kbd :keys="['Esc']" /> cancels</span>
				<Button variant="ghost" size="sm" @click="cancel">Cancel</Button>
				<Button variant="solid" size="sm" :loading="saving" @click="save">{{ props.node.submitText ?? "Save" }}</Button>
			</div>
		</div>
		<section
			v-else
			:class="styles.doc"
			:aria-label="label"
			:data-editable="editable"
			:data-markdown-document="props.node.name"
			@click="start"
		>
			<Button
				v-if="editable"
				variant="ghost"
				size="xs"
				:class="styles.editButton"
				data-edit-button
				:aria-label="`Edit ${label.toLowerCase()}`"
				@click.stop="start()"
			>
				<Icon name="pencil" :size="14" /> Edit
			</Button>
			<MarkdownView v-if="shown.trim()" :source="shown" />
			<p v-else :class="styles.placeholder">{{ editable ? `Add ${label.toLowerCase()}…` : props.node.placeholder ?? "Nothing written yet." }}</p>
		</section>
	</template>
</template>
