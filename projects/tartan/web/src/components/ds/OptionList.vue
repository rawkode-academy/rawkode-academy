<script setup lang="ts">
/**
 * A searchable list of options to pick one or several from, with arrow keys and typeahead:
 * the body of a Picker, or a list on its own inside a Popover whose trigger you draw. Emits
 * `update:modelValue` on each pick; for a single choice also `pick` and then `close`, and
 * `close` on Escape.
 */
import { computed, ref } from "vue";
import { ListboxContent, ListboxFilter, ListboxGroup, ListboxGroupLabel, ListboxItem, ListboxItemIndicator, ListboxRoot } from "reka-ui";
import { css } from "styled-system/css";
import { listbox } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
import OptionLabel from "./OptionLabel.vue";
import { groupOptions, matches, type Option } from "./types.ts";

const model = defineModel<string | string[] | undefined>();
const props = withDefaults(
	defineProps<{
		options: Option[];
		multiple?: boolean;
		searchable?: boolean;
		placeholder?: string;
		emptyText?: string;
		creatable?: boolean;
		label?: string;
	}>(),
	{ searchable: true, placeholder: "Filter…", emptyText: "No matches" },
);
const emit = defineEmits<{ create: [text: string]; pick: [value: string]; close: [] }>();
const picked = (v: unknown) => {
	if (props.multiple || typeof v !== "string") return;
	emit("pick", v);
	emit("close");
};
const search = ref("");
const styles = listbox();
const visible = computed(() => props.options.filter((o) => matches(o, search.value)));
const groups = computed(() => groupOptions(visible.value));
const canCreate = computed(() => {
	const text = search.value.trim();
	return props.creatable && text !== "" && !props.options.some((o) => o.label.toLowerCase() === text.toLowerCase());
});
const create = () => {
	emit("create", search.value.trim());
	search.value = "";
};
const local = {
	search: css({ display: "flex", alignItems: "center", gap: "2", px: "3", h: "10", borderBottomWidth: "1px", borderColor: "border.default", color: "fg.subtle" }),
	list: css({ p: "1", maxH: "min(22rem, 60vh)", overflowY: "auto", outline: "none" }),
};
</script>

<template>
	<ListboxRoot
		v-model="model as any"
		:multiple="props.multiple"
		:selection-behavior="props.multiple ? 'toggle' : 'replace'"
		highlight-on-hover
		:aria-label="props.label"
		@update:model-value="picked"
		@keydown.esc="emit('close')"
	>
		<div v-if="props.searchable" :class="local.search">
			<Icon name="search" :size="14" />
			<ListboxFilter v-model="search" :class="styles.input" :placeholder="props.placeholder" auto-focus @keydown.enter="canCreate && !visible.length && create()" />
		</div>
		<ListboxContent :class="local.list">
			<div v-if="!visible.length && !canCreate" :class="styles.empty">{{ props.emptyText }}</div>
			<ListboxGroup v-for="(g, gi) in groups" :key="g.group ?? gi">
				<ListboxGroupLabel v-if="g.group" :class="styles.label">{{ g.group }}</ListboxGroupLabel>
				<ListboxItem v-for="o in g.options" :key="o.value" :value="o.value" :disabled="o.disabled" :class="styles.item">
					<span :class="styles.itemText"><OptionLabel :option="o" /></span>
					<ListboxItemIndicator :class="styles.indicator"><Icon name="check" :size="14" /></ListboxItemIndicator>
				</ListboxItem>
			</ListboxGroup>
			<button v-if="canCreate" type="button" :class="styles.item" data-create @click="create">
				<Icon name="plus" :size="14" /> Create “{{ search.trim() }}”
			</button>
		</ListboxContent>
	</ListboxRoot>
</template>
