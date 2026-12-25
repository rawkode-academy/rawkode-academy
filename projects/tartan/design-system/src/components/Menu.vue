<script setup lang="ts">
/**
 * Actions in a list that drops from the control in the `trigger` slot. Build it from `items`,
 * or from MenuItem, MenuLabel and MenuSeparator in the default slot.
 */
import { computed, provide, useId } from "vue";
import * as machine from "@zag-js/menu";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { menu } from "@tartan/design-system/recipes";
import { menuContext } from "./internal/menu.ts";
import { Merge } from "./internal/slot.ts";
import MenuItem from "./MenuItem.vue";
import MenuLabel from "./MenuLabel.vue";
import MenuSeparator from "./MenuSeparator.vue";
import type { MenuEntry } from "./types.ts";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{ items?: MenuEntry[]; side?: "top" | "bottom" | "left" | "right"; align?: "start" | "center" | "end"; label?: string }>(),
	{ side: "bottom", align: "start" },
);
defineOptions({ inheritAttrs: false });

const listeners = new Map<string, () => void>();
const placement = computed(() => (props.align === "center" ? props.side : (`${props.side}-${props.align}` as const)));
const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `menu-${id}`,
		open: open.value,
		onOpenChange: (details: { open: boolean }) => (open.value = details.open),
		onSelect: ({ value }: { value: string }) => listeners.get(value)?.(),
		positioning: { placement: placement.value, gutter: 4, strategy: "fixed" as const },
		"aria-label": props.label,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
provide(menuContext, {
	api,
	register(value, select) {
		listeners.set(value, select);
		return () => listeners.delete(value);
	},
});
const styles = menu();
</script>

<template>
	<Merge v-bind="{ ...$attrs, ...api.getTriggerProps() }"><slot name="trigger" /></Merge>
	<Teleport v-if="api.open" to="body">
		<div v-bind="api.getPositionerProps()">
			<div v-bind="api.getContentProps()" :class="styles.content">
				<div v-bind="api.getListProps()">
					<template v-for="(entry, i) in props.items ?? []" :key="i">
						<MenuSeparator v-if="entry.kind === 'separator'" />
						<MenuLabel v-else-if="entry.kind === 'label'">{{ entry.label }}</MenuLabel>
						<MenuItem
							v-else
							:icon="entry.icon"
							:shortcut="entry.shortcut"
							:danger="entry.danger"
							:disabled="entry.disabled"
							:checked="entry.checked"
							:to="entry.to"
							:href="entry.href"
							@select="(event: Event) => entry.onSelect?.(event)"
						>{{ entry.label }}</MenuItem>
					</template>
					<slot />
				</div>
			</div>
		</div>
	</Teleport>
</template>
