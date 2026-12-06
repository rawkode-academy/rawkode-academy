<script setup lang="ts">
/**
 * A `query`: rows from one of the extension's read tools, which the web calls itself with
 * `args` and shows as `columns`, a row linking to `rowHref` (a relative template, `{key}`
 * replaced by the row's value). With `paginate`, "Load more" calls the tool again with
 * `args[param] = result[next]` until that is null (design D5).
 */
import { computed, ref, shallowRef, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { badge, button } from "styled-system/recipes";
import type { NodeOf, QueryColumnKind } from "../../lib/tartan-ui.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import PersonDisplay from "../PersonDisplay.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";

const props = defineProps<{ node: NodeOf<"query"> }>();
const context = useUiContext();

type Row = Record<string, unknown>;
const rows = shallowRef<Row[] | null>(null);
const next = ref<unknown>(null);
const error = shallowRef<unknown>();
const loadingMore = ref(false);
let controller: AbortController | undefined;

const page = async (args: Record<string, unknown>, signal?: AbortSignal) => {
	const result = await context.tool<Record<string, unknown>>(props.node.tool, args, signal);
	const items = result?.[props.node.items];
	const paginate = props.node.paginate;
	return {
		items: Array.isArray(items) ? (items as Row[]) : [],
		next: paginate ? result?.[paginate.next] ?? null : null,
	};
};

const load = async () => {
	controller?.abort();
	const current = new AbortController();
	controller = current;
	try {
		const first = await page({ ...props.node.args }, current.signal);
		if (controller !== current) return;
		rows.value = first.items;
		next.value = first.next;
		error.value = undefined;
	} catch (cause) {
		if (controller !== current || (cause instanceof DOMException && cause.name === "AbortError")) return;
		if (rows.value === null) error.value = cause;
	}
};

const more = async () => {
	const paginate = props.node.paginate;
	if (!paginate || next.value === null || next.value === undefined) return;
	loadingMore.value = true;
	try {
		const found = await page({ ...props.node.args, [paginate.param]: next.value });
		rows.value = [...(rows.value ?? []), ...found.items];
		next.value = found.next;
	} catch (cause) {
		error.value = cause;
	} finally {
		loadingMore.value = false;
	}
};

// A new render of the document (an invalidation, a filter) brings a new node: load again.
watch(() => props.node, load, { immediate: true });

/** The column that carries the row's link: the first text column. */
const linkColumn = computed(() => props.node.columns.find((c) => !c.kind || c.kind === "text" || c.kind === "link")?.key);

const hrefOf = (row: Row): string | null => {
	if (!props.node.rowHref) return null;
	let missing = false;
	const path = props.node.rowHref.replace(/\{([^}]+)\}/g, (_, key: string) => {
		const value = row[key];
		if (value === null || value === undefined) missing = true;
		return encodeURIComponent(String(value));
	});
	if (missing) return null;
	const link = context.link(path);
	return link && "to" in link ? link.to : null;
};

const asTime = (value: unknown): number | null => {
	if (typeof value === "number") return value;
	if (typeof value === "string") {
		const parsed = Date.parse(value);
		return Number.isNaN(parsed) ? null : parsed;
	}
	return null;
};

const text = (value: unknown): string =>
	value === null || value === undefined
		? "—"
		: Array.isArray(value)
		? value.join(", ")
		: typeof value === "object"
		? JSON.stringify(value)
		: String(value);

const kindOf = (kind: QueryColumnKind | undefined) => kind ?? "text";

const styles = {
	list: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
		boxShadow: "xs",
	}),
	table: css({ w: "full", borderCollapse: "collapse", fontSize: "md" }),
	th: css({
		textAlign: "left",
		fontWeight: "medium",
		fontSize: "sm",
		color: "fg.muted",
		px: "4",
		h: "9",
		bg: "bg.subtle",
		borderBottomWidth: "1px",
		borderColor: "border.default",
		whiteSpace: "nowrap",
	}),
	row: css({
		position: "relative",
		transitionProperty: "background-color",
		transitionDuration: "fast",
		_hover: { bg: "bg.subtle" },
		_focusWithin: { bg: "bg.subtle" },
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
	}),
	td: css({ px: "4", py: "2.5", verticalAlign: "middle" }),
	number: css({ fontFamily: "mono", fontSize: "sm", color: "fg.muted", whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums", w: "1%" }),
	time: css({ fontSize: "sm", color: "fg.subtle", whiteSpace: "nowrap", w: "1%" }),
	narrow: css({ w: "1%", whiteSpace: "nowrap" }),
	title: css({
		fontWeight: "semibold",
		color: "fg.default",
		_hover: { color: "accent.fg" },
		_focusVisible: { outline: "none" },
		// The link covers its whole row, so the row is the click target and shows the focus ring.
		"&::after": { content: '""', position: "absolute", inset: 0 },
		"&:focus-visible::after": { outline: "2px solid var(--colors-focus)", outlineOffset: "-2px" },
	}),
	empty: css({ p: "6", textAlign: "center", color: "fg.muted" }),
	foot: css({ display: "flex", justifyContent: "center", mt: "3" }),
};
</script>

<template>
	<ProblemAlert v-if="error && rows === null" :error="error" compact @retry="load" />
	<Skeleton v-else-if="rows === null" :rows="4" />
	<div v-else>
		<div :class="styles.list">
			<p v-if="rows.length === 0" :class="styles.empty">{{ props.node.empty ?? "Nothing here." }}</p>
			<table v-else :class="styles.table">
				<thead>
					<tr>
						<th v-for="column in props.node.columns" :key="column.key" scope="col" :class="styles.th">{{ column.title }}</th>
					</tr>
				</thead>
				<tbody>
					<tr v-for="(row, index) in rows" :key="index" :class="styles.row">
						<td
							v-for="column in props.node.columns"
							:key="column.key"
							:class="[
								styles.td,
								kindOf(column.kind) === 'number' && styles.number,
								kindOf(column.kind) === 'date' && styles.time,
								kindOf(column.kind) === 'badge' && styles.narrow,
							]"
						>
							<template v-if="column.key === linkColumn && hrefOf(row)">
								<RouterLink :to="hrefOf(row)!" :class="styles.title">{{ text(row[column.key]) }}</RouterLink>
							</template>
							<span v-else-if="kindOf(column.kind) === 'badge'" :class="badge()">{{ text(row[column.key]) }}</span>
							<PersonDisplay v-else-if="kindOf(column.kind) === 'person' && typeof row[column.key] === 'string'" :did="row[column.key] as string" />
							<time
								v-else-if="kindOf(column.kind) === 'date' && asTime(row[column.key]) !== null"
								:datetime="new Date(asTime(row[column.key])!).toISOString()"
								:title="absoluteTime(asTime(row[column.key])!)"
							>{{ relativeTime(asTime(row[column.key])!) }}</time>
							<template v-else-if="kindOf(column.kind) === 'number' && typeof row[column.key] === 'number'">
								{{ (row[column.key] as number).toLocaleString() }}
							</template>
							<template v-else>{{ text(row[column.key]) }}</template>
						</td>
					</tr>
				</tbody>
			</table>
		</div>
		<ProblemAlert v-if="error" :error="error" compact @retry="more" />
		<div v-if="props.node.paginate && next !== null && next !== undefined" :class="styles.foot">
			<button type="button" :class="button()" :disabled="loadingMore" @click="more">
				{{ loadingMore ? "Loading…" : "Load more" }}
			</button>
		</div>
	</div>
</template>
