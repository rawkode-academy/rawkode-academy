<script setup lang="ts">
/**
 * Picks one (or, with `multiple`, several) of a list a person searches by typing. The chosen
 * options of a multiple combobox show as removable chips inside the field. With `creatable`,
 * text that matches no option can be added: the combobox emits `create` with it.
 *
 * For a picker that opens from a button (a property on an issue), use Picker instead.
 */
import { computed, ref } from "vue";
import {
	ComboboxAnchor,
	ComboboxContent,
	ComboboxEmpty,
	ComboboxGroup,
	ComboboxInput,
	ComboboxItem,
	ComboboxItemIndicator,
	ComboboxLabel,
	ComboboxPortal,
	ComboboxRoot,
	ComboboxTrigger,
	ComboboxViewport,
} from "reka-ui";
import { css } from "styled-system/css";
import { chip, listbox } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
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

const search = ref("");
const styles = computed(() => listbox({ size: props.size }));
const byValue = computed(() => new Map(props.options.map((o) => [o.value, o])));
const chosen = computed<Option[]>(() =>
	props.multiple
		? ((model.value as string[] | undefined) ?? []).map((v) => byValue.value.get(v) ?? { value: v, label: v })
		: [],
);
const visible = computed(() => props.options.filter((o) => matches(o, search.value)));
const groups = computed(() => groupOptions(visible.value));
const canCreate = computed(() => {
	const text = search.value.trim();
	return props.creatable && text !== "" && !props.options.some((o) => o.label.toLowerCase() === text.toLowerCase());
});
const display = (value: unknown) => (props.multiple ? "" : (byValue.value.get(value as string)?.label ?? ""));

const remove = (value: string) => {
	model.value = ((model.value as string[] | undefined) ?? []).filter((v) => v !== value);
};
const onBackspace = (event: KeyboardEvent) => {
	if (props.multiple && search.value === "" && chosen.value.length && event.key === "Backspace") {
		remove(chosen.value[chosen.value.length - 1]!.value);
	}
};
const create = () => {
	const text = search.value.trim();
	if (!text) return;
	emit("create", text);
	search.value = "";
};
const chipStyle = css({ pr: "0.5" });
const chipRemove = css({
	display: "inline-grid",
	placeItems: "center",
	w: "4",
	h: "4",
	borderRadius: "sm",
	cursor: "pointer",
	color: "inherit",
	opacity: 0.7,
	_hover: { opacity: 1, bg: "bg.muted" },
	focusRing: "outside",
});
</script>

<template>
	<ComboboxRoot
		v-model="model as any"
		:multiple="props.multiple"
		:disabled="props.disabled"
		:required="props.required"
		ignore-filter
		open-on-click
		:reset-search-term-on-select="props.multiple"
		@update:open="(open: boolean) => { if (!open && props.multiple) search = '' }"
	>
		<ComboboxAnchor :class="styles.trigger" :data-invalid="props.invalid ? '' : undefined">
			<span :class="props.multiple ? styles.chips : styles.value">
				<template v-if="props.multiple">
					<span v-for="c in chosen" :key="c.value" :class="[chip({ hue: c.hue ?? 'neutral' }), chipStyle]">
						{{ c.label }}
						<button type="button" :class="chipRemove" :aria-label="`Remove ${c.label}`" @click.stop="remove(c.value)">
							<Icon name="x" :size="10" />
						</button>
					</span>
				</template>
				<ComboboxInput
					:id="props.id"
					v-model="search"
					:class="styles.input"
					:placeholder="props.multiple && chosen.length ? '' : props.placeholder"
					:display-value="display"
					:aria-describedby="props.describedby"
					:aria-invalid="props.invalid || undefined"
					:aria-label="props.label"
					@keydown="onBackspace"
				/>
			</span>
			<ComboboxTrigger :class="styles.icon" tabindex="-1" aria-label="Show options">
				<Icon name="chevrons-up-down" :size="14" />
			</ComboboxTrigger>
		</ComboboxAnchor>
		<ComboboxPortal>
			<ComboboxContent position="popper" :side-offset="4" :class="styles.content" :collision-padding="8">
				<ComboboxViewport :class="styles.viewport">
					<ComboboxEmpty v-if="!canCreate" :class="styles.empty">{{ props.emptyText }}</ComboboxEmpty>
					<ComboboxGroup v-for="(g, gi) in groups" :key="g.group ?? gi">
						<ComboboxLabel v-if="g.group" :class="styles.label">{{ g.group }}</ComboboxLabel>
						<ComboboxItem
							v-for="o in g.options"
							:key="o.value"
							:value="o.value"
							:text-value="o.label"
							:disabled="o.disabled"
							:class="styles.item"
						>
							<span :class="styles.itemText"><OptionLabel :option="o" /></span>
							<ComboboxItemIndicator :class="styles.indicator"><Icon name="check" :size="14" /></ComboboxItemIndicator>
						</ComboboxItem>
					</ComboboxGroup>
					<button v-if="canCreate" type="button" :class="styles.item" data-create @click="create">
						<Icon name="plus" :size="14" /> Create “{{ search.trim() }}”
					</button>
				</ComboboxViewport>
			</ComboboxContent>
		</ComboboxPortal>
	</ComboboxRoot>
</template>
