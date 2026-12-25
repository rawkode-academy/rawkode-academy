<script setup lang="ts">
/**
 * One, or with `multiple` several, of a list people search by typing. What they chose shows as
 * chips in the field. With `creatable`, text that matches nothing can be added: it emits
 * `create`. For a list that opens from a button, use Picker.
 */
import { computed, ref, useId, useTemplateRef, watch } from "vue";
import * as machine from "@zag-js/combobox";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { chip, listbox } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import OptionLabel from "./OptionLabel.vue";
import { groupOptions, matches, type Option } from "./types.ts";

const model = defineModel<string | string[] | undefined>();
const props = withDefaults(
	defineProps<{
		options: Option[];
		multiple?: boolean;
		placeholder?: string;
		emptyText?: string;
		creatable?: boolean;
		id?: string;
		describedby?: string;
		invalid?: boolean;
		required?: boolean;
		disabled?: boolean;
		size?: "sm" | "md";
		label?: string;
	}>(),
	{ placeholder: "Search…", emptyText: "No matches", size: "md" },
);
const emit = defineEmits<{ create: [text: string] }>();

const values = computed(() => ([] as (string | undefined)[]).concat(model.value ?? []).filter((v): v is string => v !== undefined));
const labelOf = (value: string) => props.options.find((o) => o.value === value)?.label ?? value;
const own = () => (props.multiple ? "" : values.value[0] ? labelOf(values.value[0]) : "");
const text = ref(own());
/** What has been typed since the list opened: the chosen label alone filters nothing. */
const query = computed(() => (text.value === own() ? "" : text.value));
watch([values, () => props.options], () => !service.state.hasTag("open") && (text.value = own()));

const visible = computed(() => props.options.filter((o) => matches(o, query.value)));
const groups = computed(() => groupOptions(visible.value));
const exact = computed(() => props.options.some((o) => o.label.toLowerCase() === query.value.trim().toLowerCase()));
const canCreate = computed(() => Boolean(props.creatable && query.value.trim() && !exact.value));

const collection = computed(() =>
	machine.collection<Option>({ items: visible.value, itemToValue: (o) => o.value, itemToString: (o) => o.label, isItemDisabled: (o) => Boolean(o.disabled) }),
);
const uid = useId();
const service = useMachine(
	machine.machine as machine.Machine<Option>,
	computed(() => ({
		id: `combobox-${uid}`,
		ids: { input: props.id ?? `combobox-${uid}-input` },
		collection: collection.value,
		multiple: props.multiple,
		value: values.value,
		onValueChange: ({ value }: { value: string[] }) => {
			model.value = props.multiple ? value : value[0];
		},
		inputValue: text.value,
		onInputValueChange: ({ inputValue }: { inputValue: string }) => (text.value = inputValue),
		onOpenChange: ({ open }: { open: boolean }) => !open && (text.value = own()),
		onCreate: props.creatable
			? ({ inputValue }: { inputValue: string }) => {
					emit("create", inputValue.trim());
					text.value = "";
				}
			: undefined,
		selectionBehavior: props.multiple ? ("clear" as const) : ("replace" as const),
		closeOnSelect: !props.multiple,
		autoHighlight: true,
		openOnClick: true,
		disabled: props.disabled,
		invalid: props.invalid,
		required: props.required,
		placeholder: props.multiple && values.value.length ? "" : props.placeholder,
		positioning: { placement: "bottom-start" as const, gutter: 4, sameWidth: true, strategy: "fixed" as const },
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const chosen = computed(() => (props.multiple ? values.value.map((v) => props.options.find((o) => o.value === v) ?? { value: v, label: v }) : []));
const remove = (value: string) => (model.value = values.value.filter((v) => v !== value));
/** Backspace in an empty box takes the last chip off. */
const onBackspace = () => {
	if (props.multiple && !text.value && values.value.length) remove(values.value.at(-1)!);
};
/** Typing opens the list a frame later, so Tab pressed at once would leave it open behind you. */
const input = useTemplateRef<HTMLInputElement>("input");
const onBlur = () => setTimeout(() => api.value.open && document.activeElement !== input.value && api.value.setOpen(false), 50);
const styles = computed(() => listbox({ size: props.size }));
</script>

<template>
	<div v-bind="api.getRootProps()" :class="styles.root">
		<div v-bind="api.getControlProps()" :class="styles.trigger">
			<span :class="props.multiple ? styles.chips : styles.value">
				<span v-for="c in chosen" :key="c.value" :class="[chip({ hue: ('hue' in c && c.hue) || 'neutral' }), styles.chip]">
					{{ c.label }}
					<button type="button" :class="styles.chipRemove" :aria-label="`Remove ${c.label}`" :disabled="props.disabled" @click.stop="remove(c.value)"><Icon name="x" :size="10" /></button>
				</span>
				<input ref="input" v-bind="api.getInputProps()" :class="styles.input" :aria-describedby="props.describedby" :aria-label="props.label" @keydown.delete="onBackspace" @blur="onBlur" />
			</span>
			<button v-bind="api.getTriggerProps()" :class="styles.icon"><Icon name="chevron-down" :size="14" /></button>
		</div>
		<Teleport v-if="api.open" to="body">
			<div v-bind="api.getPositionerProps()">
				<div v-bind="api.getContentProps()" :class="styles.content">
					<div v-bind="api.getEmptyProps()"><p v-if="!visible.length && !canCreate" :class="styles.empty">{{ props.emptyText }}</p></div>
					<div v-show="visible.length || canCreate" v-bind="api.getListProps()" :class="styles.viewport" :aria-label="props.label">
						<div v-for="(g, gi) in groups" :key="g.group ?? gi" v-bind="api.getItemGroupProps({ id: g.group ?? '' })">
							<div v-if="g.group" v-bind="api.getItemGroupLabelProps({ htmlFor: g.group })" :class="styles.label">{{ g.group }}</div>
							<div v-for="o in g.options" :key="o.value" v-bind="api.getItemProps({ item: o })" :class="styles.item">
								<span v-bind="api.getItemTextProps({ item: o })" :class="styles.itemText"><OptionLabel :option="o" /></span>
								<span v-bind="api.getItemIndicatorProps({ item: o })" :class="styles.indicator"><Icon name="check" /></span>
							</div>
						</div>
						<div v-if="canCreate" v-bind="api.getCreateItemProps()" :class="styles.item"><Icon name="plus" /> Create “{{ query.trim() }}”</div>
					</div>
				</div>
			</div>
		</Teleport>
	</div>
</template>
