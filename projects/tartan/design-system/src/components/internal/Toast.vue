<script setup lang="ts">
import { computed } from "vue";
import * as machine from "@zag-js/toast";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { toast } from "@tartan/design-system/recipes";
import Button from "../Button.vue";
import Icon from "../Icon.vue";
import IconButton from "../IconButton.vue";
import type { Tone } from "../types.ts";

const props = defineProps<{ toast: machine.Options; index: number; parent: machine.GroupService }>();
const service = useMachine(
	machine.machine,
	computed(() => ({ ...props.toast, index: props.index, parent: props.parent })),
);
const api = computed(() => machine.connect(service, normalizeProps));
const tone = computed(() => (props.toast.type ?? "neutral") as Tone);
const ICON = { neutral: "info", info: "info", success: "check", warning: "alert", danger: "alert" } as const;
const styles = computed(() => toast({ tone: tone.value }));
</script>

<template>
	<div v-bind="api.getRootProps()" :class="styles.root">
		<div v-bind="api.getContentProps()" :class="styles.content">
			<Icon :name="ICON[tone]" :class="styles.icon" />
			<div :class="styles.body">
				<div v-if="props.toast.title" v-bind="api.getTitleProps()" :class="styles.title">{{ props.toast.title }}</div>
				<div v-bind="api.getDescriptionProps()" :class="styles.description">{{ props.toast.description }}</div>
				<Button v-if="props.toast.action" v-bind="api.getActionTriggerProps() as object" size="sm" :class="styles.action">{{ props.toast.action.label }}</Button>
			</div>
			<IconButton v-bind="api.getCloseTriggerProps() as object" icon="x" label="Dismiss" size="xs" no-tooltip :class="styles.close" />
		</div>
	</div>
</template>
