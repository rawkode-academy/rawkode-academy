<script setup lang="ts">
/**
 * A list to pick one or several from, with a box to narrow it: the inside of a Picker, or on
 * its own in a Popover. For a single choice it emits `pick` and then `close`.
 */
import { computed, onMounted, ref, useId, useTemplateRef } from "vue";
import * as machine from "@zag-js/listbox";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { listbox } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import OptionLabel from "./OptionLabel.vue";
import { groupOptions, matches, type Option } from "./types.ts";

const model = defineModel<string | string[] | undefined>();
const props = withDefaults(
	defineProps<{ options: Option[]; multiple?: boolean; searchable?: boolean; placeholder?: string; emptyText?: string; creatable?: boolean; label?: string }>(),
	{ searchable: true, placeholder: "Filter…", emptyText: "No matches" },
);
const emit = defineEmits<{ create: [text: string]; pick: [value: string]; close: [] }>();

const query = ref("");
const visible = computed(() => props.options.filter((o) => matches(o, query.value)));
const groups = computed(() => groupOptions(visible.value));
const canCreate = computed(() => {
	const text = query.value.trim();
	return Boolean(props.creatable && text && !props.options.some((o) => o.label.toLowerCase() === text.toLowerCase()));
});
const values = computed(() => ([] as (string | undefined)[]).concat(model.value ?? []).filter((v): v is string => v !== undefined));
const uid = useId();
const service = useMachine(
	machine.machine as machine.Machine<Option>,
	computed(() => ({
		id: `options-${uid}`,
		collection: machine.collection<Option>({ items: visible.value, itemToValue: (o) => o.value, itemToString: (o) => o.label, isItemDisabled: (o) => Boolean(o.disabled) }),
		selectionMode: props.multiple ? ("multiple" as const) : ("single" as const),
		typeahead: !props.searchable,
		value: values.value,
		onValueChange: ({ value }: { value: string[] }) => (model.value = props.multiple ? value : value[0]),
		onSelect: ({ value }: { value: string }) => {
			if (props.multiple) return;
			emit("pick", value);
			emit("close");
		},
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const create = () => {
	emit("create", query.value.trim());
	query.value = "";
};
const box = useTemplateRef<HTMLInputElement>("box");
const list = useTemplateRef<HTMLElement>("list");
onMounted(() => requestAnimationFrame(() => (box.value ?? list.value)?.focus({ preventScroll: true })));
const styles = listbox();
</script>

<template>
	<div v-bind="api.getRootProps()" @keydown.esc="emit('close')">
		<div v-if="props.searchable" :class="styles.search">
			<Icon name="search" />
			<input
				ref="box"
				v-bind="api.getInputProps({ autoHighlight: true })"
				v-model="query"
				:class="styles.input"
				:placeholder="props.placeholder"
				:aria-label="props.label ?? props.placeholder"
				@keydown.enter="canCreate && !visible.length && create()"
			/>
		</div>
		<div v-bind="api.getContentProps()">
			<div ref="list" v-show="visible.length" v-bind="api.getListProps()" :class="styles.viewport" :aria-label="props.label" :aria-labelledby="undefined" style="max-height: min(22rem, 60vh)">
				<div v-for="(g, gi) in groups" :key="g.group ?? gi" v-bind="api.getItemGroupProps({ id: g.group ?? '' })">
					<div v-if="g.group" v-bind="api.getItemGroupLabelProps({ htmlFor: g.group })" :class="styles.label">{{ g.group }}</div>
					<div v-for="o in g.options" :key="o.value" v-bind="api.getItemProps({ item: o })" :class="styles.item">
						<span v-bind="api.getItemTextProps({ item: o })" :class="styles.itemText"><OptionLabel :option="o" /></span>
						<span v-bind="api.getItemIndicatorProps({ item: o })" :class="styles.indicator"><Icon name="check" /></span>
					</div>
				</div>
			</div>
		</div>
		<div v-if="!visible.length && !canCreate" :class="styles.empty" role="status">{{ props.emptyText }}</div>
		<div v-if="canCreate" :class="styles.viewport"><button type="button" :class="styles.item" @click="create"><Icon name="plus" /> Create “{{ query.trim() }}”</button></div>
	</div>
</template>
