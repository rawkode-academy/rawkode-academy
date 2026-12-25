<script setup lang="ts" generic="Row extends Record<string, unknown>">
/**
 * A table of records. Columns say how to read and show each cell; a sortable column sorts by
 * its value when its header is pressed (press again to reverse). A cell slot named
 * `cell-<key>` receives `{ row, value }` to render a cell richly. With `rowKey` and a `select`
 * listener, rows are pressable and keyboard reachable.
 */
import { computed, ref } from "vue";
import { table } from "@tartan/design-system/recipes";
import Icon from "./Icon.vue";

export interface Column<R> {
	key: string;
	label: string;
	value?: (row: R) => unknown;
	sortable?: boolean;
	numeric?: boolean;
	/** A CSS width, such as `8rem` or `40%`. */
	width?: string;
	/** Hide below this breakpoint, so narrow screens keep the important columns. */
	hideBelow?: "sm" | "md" | "lg";
}

const props = withDefaults(
	defineProps<{
		columns: Column<Row>[];
		rows: Row[];
		rowKey: keyof Row & string;
		caption?: string;
		density?: "compact" | "comfortable";
		selected?: unknown;
		interactive?: boolean;
	}>(),
	{ density: "comfortable" },
);
const emit = defineEmits<{ select: [row: Row] }>();
const styles = table({ density: props.density });
const sort = ref<{ key: string; dir: 1 | -1 } | null>(null);

const read = (column: Column<Row>, row: Row) => (column.value ? column.value(row) : row[column.key]);
const sorted = computed(() => {
	if (!sort.value) return props.rows;
	const column = props.columns.find((c) => c.key === sort.value!.key);
	if (!column) return props.rows;
	const dir = sort.value.dir;
	return [...props.rows].sort((a, b) => {
		const x = read(column, a);
		const y = read(column, b);
		if (x == null) return 1;
		if (y == null) return -1;
		return (typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y), undefined, { numeric: true })) * dir;
	});
});
const toggle = (key: string) => {
	sort.value = sort.value?.key === key ? (sort.value.dir === 1 ? { key, dir: -1 } : null) : { key, dir: 1 };
};
const ariaSort = (key: string) => (sort.value?.key !== key ? "none" : sort.value.dir === 1 ? "ascending" : "descending");
const HIDE = { sm: "hide-below-sm", md: "hide-below-md", lg: "hide-below-lg" } as const;
</script>

<template>
	<div :class="styles.wrapper">
		<table :class="styles.root">
			<caption v-if="props.caption" :class="styles.caption">{{ props.caption }}</caption>
			<thead :class="styles.head">
				<tr>
					<th
						v-for="c in props.columns"
						:key="c.key"
						scope="col"
						:class="[styles.header, c.hideBelow && HIDE[c.hideBelow]]"
						:style="c.width ? { width: c.width } : undefined"
						:data-numeric="c.numeric ? '' : undefined"
						:aria-sort="c.sortable ? ariaSort(c.key) : undefined"
					>
						<button v-if="c.sortable" type="button" :class="styles.sort" @click="toggle(c.key)">
							{{ c.label }}
							<Icon :name="sort?.key === c.key ? (sort.dir === 1 ? 'arrow-up' : 'arrow-down') : 'chevrons-up-down'" :size="12" />
						</button>
						<template v-else>{{ c.label }}</template>
					</th>
				</tr>
			</thead>
			<tbody :class="styles.body">
				<tr
					v-for="row in sorted"
					:key="String(row[props.rowKey])"
					:class="styles.row"
					:data-interactive="props.interactive ? '' : undefined"
					:aria-selected="props.selected !== undefined ? props.selected === row[props.rowKey] : undefined"
					:tabindex="props.interactive ? 0 : undefined"
					@click="props.interactive && emit('select', row)"
					@keydown.enter="props.interactive && emit('select', row)"
				>
					<td
						v-for="c in props.columns"
						:key="c.key"
						:class="[styles.cell, c.hideBelow && HIDE[c.hideBelow]]"
						:data-numeric="c.numeric ? '' : undefined"
					>
						<slot :name="`cell-${c.key}`" :row="row" :value="read(c, row)">{{ read(c, row) ?? "" }}</slot>
					</td>
				</tr>
			</tbody>
		</table>
		<slot v-if="!props.rows.length" name="empty" />
	</div>
</template>
