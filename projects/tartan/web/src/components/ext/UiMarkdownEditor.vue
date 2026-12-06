<script setup lang="ts">
/**
 * A `markdownEditor`: the Markdown rendered, with an editor for those who may run its `onSave`;
 * saving posts `{…onSave.payload, <name>: <text>}` (design D5). Background refreshes wait
 * while it is being edited.
 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { css } from "styled-system/css";
import { button, card, kbd } from "styled-system/recipes";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import MarkdownEditor from "../issues/MarkdownEditor.vue";
import MarkdownView from "../issues/MarkdownView.vue";
import Icon from "../ui/Icon.vue";

const props = defineProps<{ node: NodeOf<"markdownEditor"> }>();
const context = useUiContext();

const editable = computed(() => !props.node.readOnly && !!props.node.onSave && context.may(props.node.onSave.id));
const editing = ref(false);
const draft = ref(props.node.value);
const saving = ref(false);
let release: (() => void) | undefined;

watch(() => props.node.value, (value) => {
	if (!editing.value) draft.value = value;
});
watch(editing, (on) => {
	if (on) release = context.hold();
	else {
		release?.();
		release = undefined;
	}
});
onBeforeUnmount(() => release?.());

const start = () => {
	draft.value = props.node.value;
	editing.value = true;
};
const save = async () => {
	const action = props.node.onSave;
	if (!action || saving.value) return;
	if (draft.value === props.node.value) {
		editing.value = false;
		return;
	}
	saving.value = true;
	try {
		await context.run(action, { ...action.payload, [props.node.name]: draft.value });
		editing.value = false;
	} catch {
		// Shown as a toast; the draft stays.
	} finally {
		saving.value = false;
	}
};
const onKeydown = (event: KeyboardEvent) => {
	if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
		event.preventDefault();
		void save();
	}
	if (event.key === "Escape") editing.value = false;
};

const cardStyles = card();
const styles = {
	body: css({ display: "grid", gap: "3" }),
	actions: css({ display: "flex", alignItems: "center", gap: "2", justifyContent: "flex-end", flexWrap: "wrap" }),
	hint: css({ mr: "auto", fontSize: "sm", color: "fg.subtle" }),
};
</script>

<template>
	<section :class="cardStyles.root" :aria-label="props.node.label ?? props.node.name">
		<div :class="cardStyles.header">
			<h3 :class="cardStyles.title">{{ props.node.label ?? props.node.name }}</h3>
			<button v-if="editable && !editing" type="button" :class="button({ size: 'xs', variant: 'ghost' })" @click="start">Edit</button>
		</div>
		<div :class="[cardStyles.body, styles.body]" @keydown="onKeydown">
			<template v-if="editing">
				<MarkdownEditor v-model="draft" :max-length="props.node.maxLength" :placeholder="props.node.placeholder" :rows="10" />
				<div :class="styles.actions">
					<span :class="styles.hint"><kbd :class="kbd()">Ctrl</kbd> <kbd :class="kbd()">Enter</kbd> saves</span>
					<button type="button" :class="button({ variant: 'ghost', size: 'sm' })" @click="editing = false">Cancel</button>
					<button type="button" :class="button({ variant: 'solid', size: 'sm' })" :disabled="saving" @click="save">
						<Icon name="check" :size="14" /> {{ saving ? "Saving…" : "Save" }}
					</button>
				</div>
			</template>
			<MarkdownView v-else :source="props.node.value" :empty="props.node.placeholder ?? 'Nothing written yet.'" />
		</div>
	</section>
</template>
