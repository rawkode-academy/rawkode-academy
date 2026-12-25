<script setup lang="ts">
/**
 * A button that opens a list to search, as a property of an issue does: Status, Labels,
 * Assignees. Picking one closes it; with `multiple` it stays open. The `trigger` slot replaces
 * the button and receives `{ selected, open }`.
 */
import { computed, ref } from "vue";
import { css } from "@tartan/design-system/css";
import { button } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";
import OptionLabel from "./OptionLabel.vue";
import OptionList from "./OptionList.vue";
import Popover from "./Popover.vue";
import type { Option } from "./types.ts";

const model = defineModel<string | string[] | undefined>();
const props = withDefaults(
	defineProps<{
		options: Option[];
		multiple?: boolean;
		placeholder?: string;
		/** Names the property, such as "Status". */
		label: string;
		creatable?: boolean;
		width?: string;
		disabled?: boolean;
	}>(),
	{ placeholder: "None", width: "18rem" },
);
const emit = defineEmits<{ create: [text: string] }>();
const open = ref(false);
const selected = computed(() => {
	const values = ([] as (string | undefined)[]).concat(model.value ?? []);
	return props.options.filter((o) => values.includes(o.value));
});
const styles = {
	trigger: css({ justifyContent: "flex-start", maxW: "full", minW: "0", flexShrink: 1 }),
	many: css({ display: "inline-flex", alignItems: "center", gap: "2", minW: "0", overflow: "hidden" }),
	placeholder: css({ color: "fg.muted" }),
};
</script>

<template>
	<Popover v-model:open="open" :width="props.width" flush :label="props.label">
		<template #trigger>
			<slot name="trigger" :selected="selected" :open="open">
				<button
					type="button"
					:class="[button({ variant: 'ghost', size: 'sm' }), styles.trigger]"
					:aria-label="`${props.label}: ${selected.map((s) => s.label).join(', ') || props.placeholder}`"
					:disabled="props.disabled"
				>
					<span v-if="selected.length" :class="styles.many"><OptionLabel v-for="s in selected" :key="s.value" :option="s" compact /></span>
					<span v-else :class="styles.placeholder">{{ props.placeholder }}</span>
					<Icon name="chevron-down" :size="14" />
				</button>
			</slot>
		</template>
		<OptionList
			v-model="model"
			:options="props.options"
			:multiple="props.multiple"
			:creatable="props.creatable"
			:label="props.label"
			:placeholder="`Find ${props.label.toLowerCase()}`"
			@close="open = false"
			@create="(text: string) => emit('create', text)"
		/>
	</Popover>
</template>
