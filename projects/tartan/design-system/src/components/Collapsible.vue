<script setup lang="ts">
/** Something that opens in place. The `trigger` slot is the control; the default slot is what it shows. */
import { computed, useId } from "vue";
import * as machine from "@zag-js/collapsible";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { css } from "@tartan/design-system/css";
import { Merge } from "./internal/slot.ts";

const open = defineModel<boolean>("open", { default: false });
const props = defineProps<{ disabled?: boolean }>();
const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `fold-${id}`,
		open: open.value,
		onOpenChange: (details: { open: boolean }) => (open.value = details.open),
		disabled: props.disabled,
		hiddenUntilFound: true,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const content = css({ "&[hidden]:not([hidden=until-found])": { display: "none" } });
</script>

<template>
	<div v-bind="api.getRootProps()">
		<Merge v-bind="api.getTriggerProps()"><slot name="trigger" :open="api.open" /></Merge>
		<div v-bind="api.getContentProps()" :class="content"><slot /></div>
	</div>
</template>
