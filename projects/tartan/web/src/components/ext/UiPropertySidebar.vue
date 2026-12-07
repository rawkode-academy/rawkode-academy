<script setup lang="ts">
/**
 * A `propertyEditor` with layout `sidebar`: one row per property, each edited in its own
 * picker and saved on its own as soon as it changes. The new value shows at once (an
 * optimistic update) and stays until the next render brings the saved one; if the save fails
 * (shown as a toast) the property goes back to what it was.
 */
import { computed, reactive, watch } from "vue";
import { css } from "styled-system/css";
import type { NodeOf, PropertyValue } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import PropertyPicker from "../issues/PropertyPicker.vue";

const props = defineProps<{ node: NodeOf<"propertyEditor"> }>();
const context = useUiContext();

const editable = computed(() => !props.node.readOnly && !!props.node.onChange && context.may(props.node.onChange.id));
/** Values saved here that the document does not show yet, by property. */
const pending = reactive(new Map<string, PropertyValue>());
const shown = (name: string): PropertyValue | undefined => (pending.has(name) ? pending.get(name) : props.node.values[name]);

// A new render brings the saved values.
watch(() => props.node.values, () => pending.clear());

const save = async (name: string, value: PropertyValue) => {
	const action = props.node.onChange;
	if (!action) return;
	pending.set(name, value);
	const release = context.hold();
	try {
		await context.run(action, { ...action.payload, properties: { [name]: value } });
	} catch {
		pending.delete(name);
	} finally {
		release();
	}
};

const styles = {
	root: css({ display: "grid", gap: "1" }),
	title: css({
		fontSize: "xs",
		fontWeight: "semibold",
		color: "fg.muted",
		textTransform: "uppercase",
		letterSpacing: "0.05em",
		mb: "1",
	}),
	none: css({ color: "fg.muted", fontSize: "md" }),
};
</script>

<template>
	<section :class="styles.root" aria-label="Properties" data-property-sidebar :data-read-only-properties="editable ? undefined : ''">
		<h3 :class="styles.title">Properties</h3>
		<p v-if="props.node.defs.length === 0" :class="styles.none">No properties defined.</p>
		<PropertyPicker
			v-for="def in props.node.defs"
			:key="def.name"
			:def="def"
			:model-value="shown(def.name)"
			:read-only="!editable"
			:pending="pending.has(def.name)"
			variant="row"
			@update:model-value="save(def.name, $event)"
		/>
	</section>
</template>
