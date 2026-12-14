<script setup lang="ts">
/**
 * A `form`: its field nodes keep their values here, by name; submitting runs the submit action
 * with the values and the action's payload merged over them (design D5). A form whose action
 * succeeded without a danger toast starts again from its fields' values.
 */
import { onBeforeUnmount, provide, reactive, ref } from "vue";
import { isAccountId } from "../../lib/account-id.ts";
import { isDid } from "../../lib/did.ts";
import { client } from "../../lib/client.ts";
import { css } from "styled-system/css";
import { FIELD_TYPES, type NodeOf, type UiNode } from "../../lib/tartan-ui.ts";
import { formStateKey, useUiContext } from "../../lib/ui-context.ts";
import { Button } from "../ds";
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

const problem = ref("");
let mounted = true;
onBeforeUnmount(() => { mounted = false; });

// A handle or DID can exist without a forge account. Never turn a failed
// lookup into an empty field, which can change who is allowed to decide.
async function resolveAccounts(nodes: UiNode[], values: Record<string, unknown>) {
	for (const node of nodes) {
		if ("children" in node && Array.isArray(node.children)) await resolveAccounts(node.children, values);
		if (node.t !== "input" || node.inputType !== "account") continue;
		const typed = String(values[node.name] ?? "").trim();
		if (!typed && !node.required) {
			values[node.name] = "";
			continue;
		}
		let id: string | undefined | null;
		if (isAccountId(typed) || isDid(typed)) {
			const record = (await client.people([typed]))[typed];
			id = record && isAccountId(typed) ? typed : record?.account;
		} else if (typed) {
			id = (await client.resolveHandle(typed.toLowerCase().replace(/^@/, ""))).account;
		}
		if (!id || !isAccountId(id)) throw new Error("Choose a person with a linked forge account.");
		values[node.name] = id;
	}
}

const submit = async () => {
	if (busy.value) return;
	busy.value = true;
	problem.value = "";
	const form = props.node;
	const values = { ...state.values };
	const submitted = JSON.stringify(values);
	try {
		try {
			await resolveAccounts(form.fields, values);
		} catch (error) {
			problem.value = error instanceof Error ? error.message : "Could not resolve the forge account.";
			return;
		}
		if (!mounted || form !== props.node || submitted !== JSON.stringify(state.values)) return;
		const result = await context.run(form.submit.action, {
			...values,
			...form.submit.action.payload,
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
		p: { base: "4", md: "5" },
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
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
		<p v-if="problem" role="alert" data-wide :class="css({ color: 'danger.fg' })">{{ problem }}</p>
		<div :class="styles.actions" data-wide>
			<Button type="submit" variant="solid" icon="plus" :loading="busy">{{ props.node.submit.text }}</Button>
		</div>
	</form>
</template>
