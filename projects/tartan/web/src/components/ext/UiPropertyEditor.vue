<script setup lang="ts">
/**
 * A `propertyEditor`: typed properties edited as one draft with the forge's property controls,
 * and saved together: `onChange` gets `{…onChange.payload, properties: {<name>: <value>}}`
 * with the changed ones (null clears; design D5). Read only, it lists the values. Background
 * refreshes wait while there are unsaved changes.
 */
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { css } from "styled-system/css";
import { button, card, kbd } from "styled-system/recipes";
import { signedIn } from "../../lib/account.ts";
import { changedProperties, validateAll } from "../../lib/properties.ts";
import type { NodeOf, PropertyValue } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import PropertyEditor from "../issues/PropertyEditor.vue";
import PropertyValueView from "../issues/PropertyValueView.vue";
import Icon from "../ui/Icon.vue";
import UiPropertySidebar from "./UiPropertySidebar.vue";

const props = defineProps<{ node: NodeOf<"propertyEditor"> }>();
const context = useUiContext();

const editable = computed(() => !props.node.readOnly && !!props.node.onChange && context.may(props.node.onChange.id));
const draft = reactive<Record<string, PropertyValue>>({});
const reset = () => {
	for (const key of Object.keys(draft)) delete draft[key];
	Object.assign(draft, structuredClone({ ...props.node.values }));
};
reset();

const changes = computed(() => changedProperties(props.node.defs, props.node.values, draft));
const dirty = computed(() => Object.keys(changes.value).length > 0);
// Only what changes is checked: a stored value the controls would not accept must not keep
// the rest from being saved.
const errors = computed(() => validateAll(props.node.defs.filter((d) => d.name in changes.value), draft));
const valid = computed(() => Object.keys(errors.value).length === 0);
const saving = ref(false);

// A new render brings the saved values; edits in progress stay.
watch(() => props.node.values, () => {
	if (!dirty.value) reset();
});

let release: (() => void) | undefined;
watch(dirty, (on) => {
	if (on && !release) release = context.hold();
	if (!on) {
		release?.();
		release = undefined;
	}
});
onBeforeUnmount(() => release?.());

const save = async () => {
	const action = props.node.onChange;
	if (!action || !dirty.value || !valid.value || saving.value) return;
	saving.value = true;
	try {
		await context.run(action, { ...action.payload, properties: changes.value });
		// The new render replaces the values; until then the draft shows them.
		release?.();
		release = undefined;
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
};

/** People the person fields suggest: the viewer. */
const people = computed(() => [signedIn.value?.account].filter((p): p is string => !!p));
const wide = (kind: string) => kind === "longtext" || kind === "multiselect";

const cardStyles = card();
const styles = {
	grid: css({
		display: "grid",
		gap: "4",
		columnGap: "5",
		gridTemplateColumns: { base: "minmax(0, 1fr)", md: "repeat(2, minmax(0, 1fr))" },
		"& > [data-wide]": { gridColumn: "1 / -1" },
	}),
	readOnly: css({ display: "grid", gridTemplateColumns: { base: "minmax(0, 1fr)", md: "repeat(2, minmax(0, 1fr))" }, columnGap: "5" }),
	savebar: css({
		position: "sticky",
		bottom: "4",
		zIndex: 10,
		display: "flex",
		alignItems: "center",
		gap: "3",
		flexWrap: "wrap",
		p: "3",
		pl: "4",
		mx: "4",
		mb: "4",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "accent.border",
		borderRadius: "lg",
		boxShadow: "lg",
	}),
	savebarText: css({ flex: 1, fontSize: "md", color: "fg.muted", minW: "40" }),
	none: css({ color: "fg.muted", fontSize: "md" }),
};
</script>

<template>
	<UiPropertySidebar v-if="props.node.layout === 'sidebar'" :node="props.node" />
	<section v-else :class="cardStyles.root" aria-label="Properties" @keydown="onKeydown">
		<div :class="cardStyles.header"><h3 :class="cardStyles.title">Properties</h3></div>
		<div :class="cardStyles.body">
			<p v-if="props.node.defs.length === 0" :class="styles.none">No properties defined.</p>
			<div v-else-if="editable" :class="styles.grid">
				<div v-for="def in props.node.defs" :key="def.name" :data-wide="wide(def.kind) || undefined">
					<PropertyEditor v-model="draft[def.name]" :def="def" :error="errors[def.name]" :people="people" />
				</div>
			</div>
			<dl v-else :class="styles.readOnly" data-read-only-properties>
				<PropertyValueView v-for="def in props.node.defs" :key="def.name" :def="def" :value="props.node.values[def.name]" />
			</dl>
		</div>
		<div v-if="editable && dirty" :class="styles.savebar" role="region" aria-label="Unsaved changes">
			<span :class="styles.savebarText">Unsaved changes <kbd :class="kbd()">Ctrl</kbd> <kbd :class="kbd()">Enter</kbd> saves</span>
			<button type="button" :class="button({ variant: 'ghost', size: 'sm' })" @click="reset">Discard</button>
			<button type="button" :class="button({ variant: 'solid', size: 'sm' })" :disabled="!valid || saving" @click="save">
				<Icon name="check" :size="14" /> {{ saving ? "Saving…" : "Save changes" }}
			</button>
		</div>
	</section>
</template>
