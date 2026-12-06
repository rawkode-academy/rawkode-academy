<script setup lang="ts">
/**
 * A `filterBar`: changing a filter renders the same contribution again with
 * `{<name>: <value>}` merged into its props (design D5). A select is a segmented control (with
 * its options' counts) or a drop-down, by its `variant`, else segmented for up to five options;
 * a drop-down's `placeholder` is its empty choice. Text filters apply as they are typed, after a
 * pause. With `refresh` a button renders the contribution again; `end` nodes (a link button,
 * say) close the bar.
 */
import { onBeforeUnmount, ref, watch } from "vue";
import { css } from "styled-system/css";
import { button, field, segmented, switchControl } from "styled-system/recipes";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import Icon from "../ui/Icon.vue";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"filterBar"> }>();
const context = useUiContext();

type Filter = NodeOf<"filterBar">["filters"][number];
const current = (filter: Filter) => context.props[filter.name] ?? filter.value ?? null;
const textOf = (filter: Filter) => (typeof current(filter) === "string" ? String(current(filter)) : "");
const texts = ref<Record<string, string>>(Object.fromEntries(props.node.filters.map((f) => [f.name, textOf(f)])));
const set = (filter: Filter, value: unknown) => context.rerender({ [filter.name]: value });

// A text filter applies a moment after typing stops, or at once on Enter.
const TYPING_MS = 250;
const timers = new Map<string, ReturnType<typeof setTimeout>>();
const typed = (filter: Filter, now = false) => {
	clearTimeout(timers.get(filter.name));
	const apply = () => {
		timers.delete(filter.name);
		const value = texts.value[filter.name]?.trim() || null;
		if (value !== (current(filter) || null)) set(filter, value);
	};
	if (now) apply();
	else timers.set(filter.name, setTimeout(apply, TYPING_MS));
};
onBeforeUnmount(() => timers.forEach((timer) => clearTimeout(timer)));
// A new render may carry other values; a field being typed in keeps what is typed.
const focused = ref<string | null>(null);
watch(
	() => props.node,
	(node) => {
		for (const filter of node.filters) {
			if (filter.kind === "text" && focused.value !== filter.name && !timers.has(filter.name)) texts.value[filter.name] = textOf(filter);
		}
	},
);

const segmentedFor = (filter: Filter) =>
	filter.kind === "select" && (filter.variant ? filter.variant === "segmented" : (filter.options?.length ?? 0) <= 5);

const seg = segmented();
const styles = {
	bar: css({ display: "flex", flexWrap: "wrap", gap: "2", alignItems: "center" }),
	group: css({ display: "inline-flex", alignItems: "center", gap: "2" }),
	label: css({ fontSize: "sm", color: "fg.muted", fontWeight: "medium" }),
	search: css({ position: "relative", flex: "1", minW: "48", maxW: "sm" }),
	searchIcon: css({ position: "absolute", left: "2.5", top: "50%", transform: "translateY(-50%)", color: "fg.subtle", pointerEvents: "none" }),
	searchInput: css({ pl: "8 !important" }),
	select: css({ w: "auto !important", minW: "40" }),
	spacer: css({ flex: 1 }),
	end: css({ display: "inline-flex", alignItems: "center", gap: "2" }),
};
</script>

<template>
	<div :class="styles.bar" role="search">
		<template v-for="filter in props.node.filters" :key="filter.name">
			<div v-if="segmentedFor(filter)" :class="seg.root" role="group" :aria-label="filter.label ?? filter.name">
				<button
					v-for="option in filter.options"
					:key="option.value"
					type="button"
					:class="seg.item"
					:aria-pressed="current(filter) === option.value"
					@click="set(filter, option.value)"
				>
					{{ option.label ?? option.value }}
					<span v-if="option.count !== undefined" :class="seg.count">{{ option.count.toLocaleString() }}</span>
				</button>
			</div>
			<label v-else-if="filter.kind === 'select'" :class="styles.group">
				<span :class="filter.placeholder ? 'sr-only' : styles.label">{{ filter.label ?? filter.name }}</span>
				<select
					:class="[field(), styles.select]"
					:value="current(filter) ?? ''"
					@change="set(filter, ($event.target as HTMLSelectElement).value || null)"
				>
					<option v-if="filter.placeholder" value="">{{ filter.placeholder }}</option>
					<option v-for="option in filter.options" :key="option.value" :value="option.value">
						{{ option.label ?? option.value }}{{ option.count !== undefined ? ` (${option.count})` : "" }}
					</option>
				</select>
			</label>
			<label v-else-if="filter.kind === 'text'" :class="styles.search">
				<span class="sr-only">{{ filter.label ?? filter.name }}</span>
				<Icon name="search" :class="styles.searchIcon" :size="14" />
				<input
					v-model="texts[filter.name]"
					type="search"
					:class="[field(), styles.searchInput]"
					:placeholder="filter.placeholder ?? filter.label ?? filter.name"
					@input="typed(filter)"
					@keydown.enter.prevent="typed(filter, true)"
					@search="typed(filter, true)"
					@focus="focused = filter.name"
					@blur="focused = null"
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
		<span :class="styles.spacer" />
		<span v-if="props.node.refresh || props.node.end?.length" :class="styles.end">
			<button
				v-if="props.node.refresh"
				type="button"
				:class="button({ variant: 'ghost', size: 'md' })"
				aria-label="Refresh"
				title="Refresh"
				@click="context.rerender({})"
			>
				<Icon name="refresh" />
			</button>
			<UiNodeView v-for="(node, index) in props.node.end" :key="index" :node="node" />
		</span>
	</div>
</template>
