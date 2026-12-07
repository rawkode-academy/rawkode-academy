<script setup lang="ts">
/**
 * Picks one of a short, fixed list. For a long list, or one a person searches, use Combobox.
 * Takes Field's slot props.
 */
import { computed } from "vue";
import {
	SelectContent,
	SelectGroup,
	SelectItem,
	SelectItemIndicator,
	SelectItemText,
	SelectLabel,
	SelectPortal,
	SelectRoot,
	SelectSeparator,
	SelectTrigger,
	SelectViewport,
} from "reka-ui";
import { listbox } from "styled-system/recipes";
import Icon from "../ui/Icon.vue";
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
const styles = computed(() => listbox({ size: props.size }));
const selected = computed(() => props.options.find((o) => o.value === model.value));
const groups = computed(() => groupOptions(props.options));
</script>

<template>
	<SelectRoot v-model="model" :disabled="props.disabled" :required="props.required" :name="props.name">
		<SelectTrigger
			:id="props.id"
			:class="styles.trigger"
			:aria-describedby="props.describedby"
			:aria-invalid="props.invalid || undefined"
			:aria-label="props.label"
		>
			<span :class="styles.value">
				<OptionLabel v-if="selected" :option="selected" compact />
				<span v-else :class="styles.placeholder">{{ props.placeholder }}</span>
			</span>
			<Icon name="chevrons-up-down" :size="14" :class="styles.icon" />
		</SelectTrigger>
		<SelectPortal>
			<SelectContent position="popper" :side-offset="4" :class="styles.content" :collision-padding="8">
				<SelectViewport :class="styles.viewport">
					<template v-for="(g, gi) in groups" :key="g.group ?? gi">
						<SelectSeparator v-if="gi > 0" :class="styles.separator" />
						<SelectGroup>
							<SelectLabel v-if="g.group" :class="styles.label">{{ g.group }}</SelectLabel>
							<SelectItem
								v-for="o in g.options"
								:key="o.value"
								:value="o.value"
								:disabled="o.disabled"
								:text-value="o.label"
								:class="styles.item"
							>
								<SelectItemText :class="styles.itemText"><OptionLabel :option="o" /></SelectItemText>
								<SelectItemIndicator :class="styles.indicator"><Icon name="check" :size="14" /></SelectItemIndicator>
							</SelectItem>
						</SelectGroup>
					</template>
				</SelectViewport>
			</SelectContent>
		</SelectPortal>
	</SelectRoot>
</template>
