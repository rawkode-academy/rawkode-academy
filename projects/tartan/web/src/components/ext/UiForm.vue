<script setup lang="ts">
/**
 * A `form`: its field nodes keep their values here, by name; submitting runs the submit action
 * with the values and the action's payload merged over them (design D5). A form whose action
 * succeeded without a danger toast starts again from its fields' values.
 */
import { provide, reactive, ref } from "vue";
import { css } from "styled-system/css";
import { button } from "styled-system/recipes";
import { FIELD_TYPES, type NodeOf, type UiNode } from "../../lib/tartan-ui.ts";
import { formStateKey, useUiContext } from "../../lib/ui-context.ts";
import Icon from "../ui/Icon.vue";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"form"> }>();
const context = useUiContext();

/** The fields' starting values: those inside nested layout nodes too. */
const initial = (nodes: UiNode[], into: Record<string, unknown> = {}): Record<string, unknown> => {
	for (const node of nodes) {
		if ((FIELD_TYPES as readonly string[]).includes(node.t)) {
			const field = node as NodeOf<"input" | "textarea" | "select" | "checkbox">;
			into[field.name] = field.t === "checkbox"
				? field.value ?? false
				: field.t === "select" && field.multiple
				? [...(Array.isArray(field.value) ? field.value : [])]
				: field.value ?? "";
		} else if ("children" in node && Array.isArray(node.children)) {
			initial(node.children, into);
		}
	}
	return into;
};

const state = reactive({ values: initial(props.node.fields) });
provide(formStateKey, state);
const busy = ref(false);

const submit = async () => {
	if (busy.value) return;
	busy.value = true;
	try {
		const result = await context.run(props.node.submit.action, {
			...state.values,
			...props.node.submit.action.payload,
		});
		if (result && result.toast?.tone !== "danger") state.values = initial(props.node.fields);
	} catch {
		// Shown as a toast; the values stay for another try.
	} finally {
		busy.value = false;
	}
};

const styles = {
	form: css({
		display: "grid",
		gap: "4",
		p: "4",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		boxShadow: "xs",
		gridTemplateColumns: { base: "minmax(0, 1fr)", md: "repeat(2, minmax(0, 1fr))" },
		// Text areas and the actions take the whole width.
		"& > [data-wide]": { gridColumn: "1 / -1" },
	}),
	actions: css({ display: "flex", justifyContent: "flex-end", gap: "2" }),
};
</script>

<template>
	<form v-if="context.may(props.node.submit.action.id)" :class="styles.form" @submit.prevent="submit">
		<UiNodeView v-for="(field, index) in props.node.fields" :key="index" :node="field" />
		<div :class="styles.actions" data-wide>
			<button type="submit" :class="button({ variant: 'solid' })" :disabled="busy">
				<Icon name="plus" :size="14" /> {{ props.node.submit.text }}
			</button>
		</div>
	</form>
</template>
