<script setup lang="ts">
/**
 * A list of places with a box to find one: a repository's projects, its branches. Type to
 * narrow it, arrows to move, Enter to go. The `trigger` slot replaces the default control,
 * which shows `current`.
 */
import { computed, ref, useId, watch } from "vue";
import * as machine from "@zag-js/menu";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { css } from "@tartan/design-system/css";
import { field, menu, place } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import { Press } from "./internal/Press.ts";
import { Merge } from "./internal/slot.ts";
import { type JumpItem, matches, type To } from "./types.ts";

const open = defineModel<boolean>("open", { default: false });
const props = withDefaults(
	defineProps<{
		items: JumpItem[];
		/** The value of the item you are at. */
		current?: string;
		/** What the control says when you are at none of them. */
		placeholder?: string;
		/** Names the list, and the box: "Find a project". */
		label: string;
		emptyText?: string;
		/** A last line that leads to the whole list: `All 76`. */
		all?: { label: string; to?: To; href?: string };
		/** How many to show before anything is typed. */
		limit?: number;
	}>(),
	{ placeholder: "Choose", emptyText: "Nothing by that name", limit: 8 },
);
const emit = defineEmits<{ select: [value: string] }>();
defineOptions({ inheritAttrs: false });

const query = ref("");
watch(open, (now) => now && (query.value = ""));
const here = computed(() => props.items.find((item) => item.value === props.current));
const shown = computed(() => {
	const found = props.items.filter((item) => matches(item, query.value));
	return query.value.trim() ? found.slice(0, 50) : found.slice(0, props.limit);
});

const id = useId();
const service = useMachine(
	machine.machine,
	computed(() => ({
		id: `jump-${id}`,
		open: open.value,
		onOpenChange: (details: { open: boolean }) => (open.value = details.open),
		onSelect: ({ value }: { value: string }) => value !== "jump:all" && emit("select", value),
		popupType: "dialog" as const,
		autoHighlight: true,
		typeahead: false,
		positioning: { placement: "bottom-start" as const, gutter: 6, strategy: "fixed" as const },
		"aria-label": props.label,
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const styles = menu();
const wide = css({ w: "22.5rem" });
</script>

<template>
	<Merge v-bind="{ ...$attrs, ...api.getTriggerProps() }">
		<slot name="trigger" :current="here">
			<button type="button" :class="place().menuTrigger">{{ here?.label ?? props.placeholder }}<Icon name="chevron-down" :size="14" /></button>
		</slot>
	</Merge>
	<Teleport v-if="api.open" to="body">
		<div v-bind="api.getPositionerProps()">
			<div v-bind="api.getContentProps()" :class="[styles.content, wide]">
				<div :class="styles.search">
					<input v-bind="api.getInputProps()" v-model="query" :class="field()" :placeholder="props.label" :aria-label="props.label" />
				</div>
				<div v-bind="api.getListProps()">
					<Press
						v-for="item in shown"
						:key="item.value"
						as="div"
						:to="item.to"
						:href="item.href"
						v-bind="api.getItemProps({ value: item.value, valueText: item.label })"
						:class="styles.item"
						:aria-current="item.value === props.current ? 'page' : undefined"
					>
						<b :class="css({ fontWeight: 'semibold' })">{{ item.label }}</b>
						<span v-if="item.meta" :class="styles.meta">{{ item.meta }}</span>
					</Press>
					<Press
						v-if="props.all && !query.trim()"
						as="div"
						:to="props.all.to"
						:href="props.all.href"
						v-bind="api.getItemProps({ value: 'jump:all', valueText: props.all.label })"
						:class="[styles.item, css({ color: 'accent.fg' })]"
					>{{ props.all.label }}</Press>
				</div>
				<div v-bind="api.getEmptyProps()"><p v-if="!shown.length" :class="styles.empty">{{ props.emptyText }}</p></div>
			</div>
		</div>
	</Teleport>
</template>
