<script setup lang="ts">
/**
 * A `filterBar`: changing a filter renders the same contribution again with
 * `{<name>: <value>}` merged into its props (design D5). A select of a few options is a
 * segmented control, of more a drop-down; text filters apply when the field changes.
 */
import { ref } from "vue";
import { css } from "styled-system/css";
import { field, segmented, switchControl } from "styled-system/recipes";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import Icon from "../ui/Icon.vue";

const props = defineProps<{ node: NodeOf<"filterBar"> }>();
const context = useUiContext();

type Filter = NodeOf<"filterBar">["filters"][number];
const current = (filter: Filter) => context.props[filter.name] ?? filter.value ?? null;
const texts = ref<Record<string, string>>(
	Object.fromEntries(props.node.filters.map((f) => [f.name, typeof current(f) === "string" ? String(current(f)) : ""])),
);
const set = (filter: Filter, value: unknown) => context.rerender({ [filter.name]: value });

const seg = segmented();
const styles = {
	bar: css({ display: "flex", flexWrap: "wrap", gap: "3", alignItems: "center" }),
	group: css({ display: "inline-flex", alignItems: "center", gap: "2" }),
	label: css({ fontSize: "sm", color: "fg.muted", fontWeight: "medium" }),
	search: css({ position: "relative", minW: "48", maxW: "sm" }),
	searchIcon: css({ position: "absolute", left: "2.5", top: "50%", transform: "translateY(-50%)", color: "fg.subtle", pointerEvents: "none" }),
	searchInput: css({ pl: "8 !important" }),
	select: css({ w: "auto !important", minW: "40" }),
};
</script>

<template>
	<div :class="styles.bar" role="search">
		<template v-for="filter in props.node.filters" :key="filter.name">
			<div
				v-if="filter.kind === 'select' && (filter.options?.length ?? 0) <= 5"
				:class="seg.root"
				role="group"
				:aria-label="filter.label ?? filter.name"
			>
				<button
					v-for="option in filter.options"
					:key="option.value"
					type="button"
					:class="seg.item"
					:aria-pressed="current(filter) === option.value"
					@click="set(filter, option.value)"
				>
					{{ option.label ?? option.value }}
				</button>
			</div>
			<label v-else-if="filter.kind === 'select'" :class="styles.group">
				<span :class="styles.label">{{ filter.label ?? filter.name }}</span>
				<select
					:class="[field({ size: 'sm' }), styles.select]"
					:value="current(filter) ?? ''"
					@change="set(filter, ($event.target as HTMLSelectElement).value || null)"
				>
					<option v-for="option in filter.options" :key="option.value" :value="option.value">
						{{ option.label ?? option.value }}
					</option>
				</select>
			</label>
			<label v-else-if="filter.kind === 'text'" :class="styles.search">
				<span class="sr-only">{{ filter.label ?? filter.name }}</span>
				<Icon name="search" :class="styles.searchIcon" :size="14" />
				<input
					v-model="texts[filter.name]"
					type="search"
					:class="[field({ size: 'sm' }), styles.searchInput]"
					:placeholder="filter.label ?? filter.name"
					@change="set(filter, texts[filter.name] || null)"
				/>
			</label>
			<span v-else :class="styles.group">
				<button
					type="button"
					role="switch"
					:class="switchControl()"
					:aria-checked="current(filter) === true"
					:aria-label="filter.label ?? filter.name"
					@click="set(filter, current(filter) !== true)"
				/>
				<span :class="styles.label">{{ filter.label ?? filter.name }}</span>
			</span>
		</template>
	</div>
</template>
