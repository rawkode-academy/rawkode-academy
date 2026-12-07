<script setup lang="ts">
/** A `button`: runs its action with the action's payload. Hidden from callers who may not run it. */
import { ref } from "vue";
import { css } from "styled-system/css";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { Button } from "../ds";

const props = defineProps<{ node: NodeOf<"button"> }>();
const context = useUiContext();
const busy = ref(false);
/** In a stack (a one-column grid) a button keeps its own width. */
const natural = css({ justifySelf: "start" });

const variant = () =>
	props.node.tone === "danger" ? "danger" : props.node.tone === "success" || props.node.tone === "info" ? "solid" : "outline";

const press = async () => {
	busy.value = true;
	try {
		await context.run(props.node.action, { ...props.node.action.payload });
	} catch {
		// Shown as a toast.
	} finally {
		busy.value = false;
	}
};
</script>

<template>
	<Button
		v-if="context.may(props.node.action.id)"
		:variant="variant()"
		size="sm"
		:class="natural"
		:loading="busy"
		@click="press"
	>{{ props.node.text }}</Button>
</template>
