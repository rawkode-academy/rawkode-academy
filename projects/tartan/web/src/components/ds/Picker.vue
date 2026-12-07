<script setup lang="ts">
/**
 * A button that opens a searchable list of options, as a property on an issue does: Status,
 * Labels, Assignees. Picking one closes it; with `multiple`, it stays open to pick several.
 * The `trigger` slot replaces the default button and receives `{ selected }`.
 */
import { computed, ref } from "vue";
import { css } from "styled-system/css";
import { button } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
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
		/** Names the list for screen readers, such as "Status". */
		label: string;
		creatable?: boolean;
		width?: string;
		disabled?: boolean;
	}>(),
	{ placeholder: "None", width: "16rem" },
);
const emit = defineEmits<{ create: [text: string] }>();
const open = ref(false);
const selected = computed(() => {
	const values = ([] as (string | undefined)[]).concat(model.value ?? []);
	return props.options.filter((o) => values.includes(o.value));
});
const pick = () => {
	if (!props.multiple) open.value = false;
};
const styles = {
	trigger: css({ justifyContent: "flex-start", maxW: "full", minW: "0" }),
	many: css({ display: "inline-flex", alignItems: "center", gap: "1.5", minW: "0", overflow: "hidden" }),
	placeholder: css({ color: "fg.subtle" }),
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
					<span v-if="selected.length" :class="styles.many">
						<OptionLabel v-for="s in selected" :key="s.value" :option="s" compact />
					</span>
					<span v-else :class="styles.placeholder">{{ props.placeholder }}</span>
					<Icon name="chevron-down" :size="12" />
				</button>
			</slot>
		</template>
		<OptionList
			v-model="model"
			:options="props.options"
			:multiple="props.multiple"
			:creatable="props.creatable"
			:label="props.label"
			:placeholder="`${props.label}…`"
			@pick="pick"
			@create="(t: string) => emit('create', t)"
		/>
	</Popover>
</template>
