<script setup lang="ts">
/**
 * Panels of one thing, one at a time. Each tab's panel is the slot named after its value.
 * Pages of a repository are links in the path at the top, not tabs.
 */
import { computed, useId } from "vue";
import * as machine from "@zag-js/tabs";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { css } from "@tartan/design-system/css";
import { tabs } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import type { IconName } from "./types.ts";

const model = defineModel<string>();
const props = withDefaults(
	defineProps<{ items: { value: string; label: string; icon?: IconName; count?: number; disabled?: boolean }[]; size?: "sm" | "md"; label?: string }>(),
	{ size: "md" },
);
const uid = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `tabs-${uid}`,
		value: model.value ?? props.items[0]?.value ?? null,
		onValueChange: ({ value }: { value: string | null }) => (model.value = value ?? undefined),
		activationMode: "manual" as const,
		translations: props.label ? { listLabel: props.label } : undefined,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const styles = computed(() => tabs({ size: props.size }));
const count = css({ color: "fg.muted", fontWeight: "normal", fontVariantNumeric: "tabular-nums" });
</script>

<template>
	<div v-bind="api.getRootProps()">
		<div v-bind="api.getListProps()" :class="styles.list">
			<button v-for="t in props.items" :key="t.value" v-bind="api.getTriggerProps({ value: t.value, disabled: t.disabled })" :class="styles.tab">
				<Icon v-if="t.icon" :name="t.icon" />
				{{ t.label }}
				<span v-if="t.count !== undefined" :class="count">{{ t.count }}</span>
			</button>
			<slot name="end" />
		</div>
		<div v-for="t in props.items" :key="t.value" v-bind="api.getContentProps({ value: t.value })" :class="styles.panel"><slot :name="t.value" /></div>
	</div>
</template>
