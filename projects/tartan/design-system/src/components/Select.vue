<script setup lang="ts">
/**
 * One of a short, fixed list. For a long list, or one people search, use Combobox. Takes
 * Field's slot props.
 */
import { computed, useId } from "vue";
import * as machine from "@zag-js/select";
import { normalizeProps, useMachine } from "@zag-js/vue";
import { listbox } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import OptionLabel from "./OptionLabel.vue";
import { groupOptions, type Option } from "./types.ts";

const model = defineModel<string | undefined>();
const props = withDefaults(
	defineProps<{
		options: Option[];
		placeholder?: string;
		id?: string;
		describedby?: string;
		invalid?: boolean;
		required?: boolean;
		disabled?: boolean;
		size?: "sm" | "md";
		name?: string;
		/** Names the control when no Field label does. */
		label?: string;
	}>(),
	{ placeholder: "Select…", size: "md" },
);
const uid = useId();
const collection = computed(() =>
	machine.collection<Option>({ items: props.options, itemToValue: (o) => o.value, itemToString: (o) => o.label, isItemDisabled: (o) => Boolean(o.disabled) }),
);
const service = useMachine(
	machine.machine as machine.Machine<Option>,
	computed(() => ({
		id: `select-${uid}`,
		ids: { trigger: props.id ?? `select-${uid}-trigger` },
		collection: collection.value,
		value: model.value === undefined ? [] : [model.value],
		onValueChange: ({ value }: { value: string[] }) => (model.value = value[0]),
		disabled: props.disabled,
		invalid: props.invalid,
		required: props.required,
		name: props.name,
		loopFocus: true,
		positioning: { placement: "bottom-start" as const, gutter: 4, sameWidth: true, strategy: "fixed" as const },
	})),
);
const api = computed(() => machine.connect(service, normalizeProps));
const styles = computed(() => listbox({ size: props.size }));
const selected = computed(() => props.options.find((o) => o.value === model.value));
const groups = computed(() => groupOptions(props.options));
</script>

<template>
	<div v-bind="api.getRootProps()" :class="styles.root">
		<div v-bind="api.getControlProps()">
			<button v-bind="api.getTriggerProps()" :class="styles.trigger" :aria-describedby="props.describedby" :aria-label="props.label">
				<span :class="styles.value">
					<OptionLabel v-if="selected" :option="selected" compact />
					<span v-else :class="styles.placeholder">{{ props.placeholder }}</span>
				</span>
				<Icon name="chevron-down" :size="14" :class="styles.icon" />
			</button>
		</div>
		<select v-if="props.name" v-bind="api.getHiddenSelectProps()">
			<option v-for="o in props.options" :key="o.value" :value="o.value">{{ o.label }}</option>
		</select>
		<Teleport v-if="api.open" to="body">
			<div v-bind="api.getPositionerProps()">
				<div v-bind="api.getContentProps()" :class="styles.content">
					<div v-bind="api.getListProps()" :class="styles.viewport">
						<template v-for="(g, gi) in groups" :key="g.group ?? gi">
							<div v-if="gi > 0" :class="styles.separator" />
							<div v-bind="api.getItemGroupProps({ id: g.group ?? '' })">
								<div v-if="g.group" v-bind="api.getItemGroupLabelProps({ htmlFor: g.group })" :class="styles.label">{{ g.group }}</div>
								<div v-for="o in g.options" :key="o.value" v-bind="api.getItemProps({ item: o })" :class="styles.item">
									<span v-bind="api.getItemTextProps({ item: o })" :class="styles.itemText"><OptionLabel :option="o" /></span>
									<span v-bind="api.getItemIndicatorProps({ item: o })" :class="styles.indicator"><Icon name="check" /></span>
								</div>
							</div>
						</template>
					</div>
				</div>
			</div>
		</Teleport>
	</div>
</template>
