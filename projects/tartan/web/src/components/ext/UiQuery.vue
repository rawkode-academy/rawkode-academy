<script setup lang="ts">
/**
 * A `query`: rows from one of the extension's read tools, which the web calls itself with
 * `args`, a row linking to `rowHref` (a relative template, `{key}` replaced by the row's
 * value). With `paginate`, "Load more" calls the tool again with `args[param] = result[next]`
 * until that is null (design D5).
 *
 * A table shows a header and a cell per column; a list (`layout: "list"`) shows two-line
 * rows, each cell where its column's `place` says: an icon leading, the title with an id
 * beside it, a time aside, and the rest (people, badges, property chips) below.
 */
import { computed, ref, shallowRef, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { badge } from "styled-system/recipes";
import { iconFor } from "../../lib/icons.ts";
import { isTone, type NodeOf, type QueryColumn, type QueryPlace, type Tone } from "../../lib/tartan-ui.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import type { PropertyDef, PropertyValue } from "../../lib/types.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { Button, EmptyState } from "../ds";
import PersonDisplay from "../PersonDisplay.vue";
import Icon from "../ui/Icon.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";
import { toneBadge, toneText } from "./nodes.ts";
import PersonAvatar from "./PersonAvatar.vue";
import PropertyChips from "./PropertyChips.vue";

const props = defineProps<{ node: NodeOf<"query"> }>();
const context = useUiContext();

type Row = Record<string, unknown>;
const rows = shallowRef<Row[] | null>(null);
/** The first page's result, for the fields columns read beside the rows (chips' defs). */
const first = shallowRef<Record<string, unknown>>({});
const next = ref<unknown>(null);
const error = shallowRef<unknown>();
const loadingMore = ref(false);
let controller: AbortController | undefined;

const page = async (args: Record<string, unknown>, signal?: AbortSignal) => {
	const result = await context.tool<Record<string, unknown>>(props.node.tool, args, signal);
	const items = result?.[props.node.items];
	const paginate = props.node.paginate;
	return {
		result: result ?? {},
		items: Array.isArray(items) ? (items as Row[]) : [],
		next: paginate ? result?.[paginate.next] ?? null : null,
	};
};

const load = async () => {
	controller?.abort();
	const current = new AbortController();
	controller = current;
	try {
		const found = await page({ ...props.node.args }, current.signal);
		if (controller !== current) return;
		rows.value = found.items;
		first.value = found.result;
		next.value = found.next;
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

const kindOf = (column: QueryColumn) => column.kind ?? "text";
const isTextual = (column: QueryColumn) => kindOf(column) === "text" || kindOf(column) === "link";

/** The column that carries the row's link: the title in a list, else the first text column. */
const linkColumn = computed(() => {
	const titled = props.node.columns.find((c) => placeOf(c) === "title" && isTextual(c));
	return (titled ?? props.node.columns.find(isTextual))?.key;
});

const firstText = computed(() => props.node.columns.find(isTextual)?.key);
const placeOf = (column: QueryColumn): QueryPlace => {
	if (column.place) return column.place;
	const kind = kindOf(column);
	if (kind === "icon") return "lead";
	if (kind === "id" || column.key === firstText.value) return "title";
	if (kind === "date") return "aside";
	return "meta";
};
const placed = (place: QueryPlace) => props.node.columns.filter((c) => placeOf(c) === place);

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

const isBlank = (value: unknown) =>
	value === null || value === undefined || value === "" || (Array.isArray(value) && value.length === 0);

const toneOf = (column: QueryColumn, value: unknown): Tone | undefined => {
	const tone = column.tones?.[String(value)];
	return isTone(tone) ? tone : undefined;
};

/** The name of an actor who is not a person of this forge, such as an extension. */
const nameOf = (value: unknown): string | null => {
	const name = typeof value === "object" && value !== null ? (value as { name?: unknown }).name : undefined;
	return typeof name === "string" && name !== "" ? name : null;
};

/** A person cell: an account id or DID, or an actor `{id, kind?, onBehalfOf?}`. */
const actorOf = (value: unknown): { id: string; agent: boolean; forWhom?: string } | null => {
	if (typeof value === "string") return { id: value, agent: false };
	if (typeof value !== "object" || value === null) return null;
	const actor = value as { id?: unknown; kind?: unknown; onBehalfOf?: unknown };
	if (typeof actor.id !== "string") return null;
	const behalf = typeof actor.onBehalfOf === "string" ? actor.onBehalfOf : undefined;
	if (actor.kind === "agent" && behalf) return { id: behalf, agent: true };
	return { id: actor.id, agent: false, forWhom: behalf };
};

const defsOf = (column: QueryColumn): PropertyDef[] => {
	const defs = column.defs ? first.value[column.defs] : undefined;
	return Array.isArray(defs) ? (defs as PropertyDef[]) : [];
};
const valuesOf = (value: unknown): Record<string, PropertyValue> =>
	typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Record<string, PropertyValue>) : {};

/** People among a row's properties (an assignee): shown as avatars at the row's end. */
const peopleOf = (row: Row): { key: string; title: string; id: string }[] =>
	placed("meta")
		.filter((c) => kindOf(c) === "chips")
		.flatMap((c) => {
			const values = valuesOf(row[c.key]);
			return defsOf(c)
				.filter((d) => d.kind === "person" && typeof values[d.name] === "string" && values[d.name] !== "")
				.map((d) => ({ key: `${c.key}:${d.name}`, title: d.label ?? d.name.charAt(0).toUpperCase() + d.name.slice(1), id: values[d.name] as string }));
		});
/** Whether rows can have a person among their properties: they keep a place for one. */
const hasPeople = computed(() =>
	placed("meta").some((c) => kindOf(c) === "chips" && defsOf(c).some((d) => d.kind === "person")),
);

const styles = {
	list: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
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
		_hover: { bg: "bg.hover" },
		_focusWithin: { bg: "bg.hover" },
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
	}),
	td: css({ px: "4", py: "2.5", verticalAlign: "middle" }),
	number: css({ fontFamily: "mono", fontSize: "sm", color: "fg.muted", whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums", w: "1%" }),
	time: css({ fontSize: "sm", color: "fg.subtle", whiteSpace: "nowrap", w: "1%" }),
	narrow: css({ w: "1%", whiteSpace: "nowrap" }),
	title: css({
		fontWeight: "medium",
		color: "fg.default",
		_focusVisible: { outline: "none" },
		// The link covers its whole row, so the row is the click target and shows the focus ring.
		"&::after": { content: '""', position: "absolute", inset: 0 },
		"&:focus-visible::after": { outline: "2px solid var(--colors-focus)", outlineOffset: "-2px", borderRadius: "inherit" },
	}),
	// List rows, one line on a wide screen: lead, title and id, meta (chips), aside (people,
	// time). On a phone the meta wraps under the title.
	item: css({
		display: "flex",
		flexWrap: { base: "wrap", md: "nowrap" },
		alignItems: "center",
		columnGap: "3",
		rowGap: "1.5",
		minH: "12",
		px: { base: "3", md: "4" },
		py: { base: "2.5", md: "1.5" },
	}),
	lead: css({ display: "inline-flex", alignItems: "center", justifyContent: "center", w: "4", flexShrink: 0, color: "fg.muted" }),
	line: css({ display: "flex", alignItems: "baseline", gap: "2", minW: 0, flex: { base: "1 1 0", md: "1 1 auto" } }),
	strong: css({ fontWeight: "medium" }),
	lineTitle: css({ fontSize: "md", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: { base: "normal", md: "nowrap" }, minW: 0 }),
	id: css({ flexShrink: 0, fontSize: "sm", color: "fg.subtle", fontVariantNumeric: "tabular-nums" }),
	aside: css({
		display: "flex",
		gap: "3",
		alignItems: "center",
		justifyContent: "flex-end",
		flexShrink: 0,
		fontSize: "sm",
		color: "fg.subtle",
		whiteSpace: "nowrap",
	}),
	asideTime: css({ minW: { md: "24" }, textAlign: "right", fontVariantNumeric: "tabular-nums" }),
	people: css({ display: "inline-flex", alignItems: "center", "& > * + *": { ml: "-1.5" } }),
	nobody: css({
		display: { base: "none", md: "inline-block" },
		w: "6",
		h: "6",
		borderRadius: "full",
		borderWidth: "1px",
		borderStyle: "dashed",
		borderColor: "border.strong",
	}),
	meta: css({
		order: { base: 3, md: 0 },
		flex: { base: "1 0 100%", md: "0 1 auto" },
		display: "flex",
		gap: "1.5",
		flexWrap: { base: "wrap", md: "nowrap" },
		alignItems: "center",
		justifyContent: { base: "flex-start", md: "flex-end" },
		// Under the title, past the lead.
		pl: { base: "7", md: "0" },
		fontSize: "sm",
		color: "fg.subtle",
		minW: 0,
		overflow: { md: "hidden" },
		"&:empty": { display: "none" },
	}),
	metaCell: css({ display: "inline-flex", alignItems: "center", gap: "1", minW: 0, whiteSpace: "nowrap", flexShrink: 0 }),
	metaChips: css({ minW: 0, flexShrink: 1 }),
	badge: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "6",
		px: "2",
		flexShrink: 0,
		borderRadius: "sm",
		borderWidth: "1px",
		borderColor: "border.default",
		bg: "bg.surface",
		color: "fg.muted",
		fontSize: "sm",
		fontWeight: "medium",
		whiteSpace: "nowrap",
	}),
	foot: css({ display: "flex", justifyContent: "center", mt: "4" }),
};
</script>

<template>
	<ProblemAlert v-if="error && rows === null" :error="error" compact @retry="load" />
	<div v-else-if="rows === null" :class="styles.list" aria-busy="true">
		<Skeleton :rows="4" />
	</div>
	<div v-else>
		<EmptyState v-if="rows.length === 0" icon="inbox" :title="props.node.empty ?? 'Nothing here.'" />
		<div v-else :class="styles.list">
			<ul v-if="props.node.layout === 'list'" role="list" :aria-busy="loadingMore">
				<li v-for="(row, index) in rows" :key="index" :class="[styles.row, styles.item]">
					<span :class="styles.lead">
						<template v-for="column in placed('lead')" :key="column.key">
							<Icon
								v-if="kindOf(column) === 'icon'"
								:name="iconFor(column.icons?.[String(row[column.key])])"
								:class="toneOf(column, row[column.key]) ? toneText[toneOf(column, row[column.key])!] : undefined"
								:label="text(row[column.key])"
							/>
							<template v-else>{{ text(row[column.key]) }}</template>
						</template>
					</span>
					<div :class="styles.line">
						<template v-for="column in placed('title')" :key="column.key">
							<RouterLink
								v-if="column.key === linkColumn && hrefOf(row)"
								:to="hrefOf(row)!"
								:class="[styles.title, styles.lineTitle]"
							>{{ text(row[column.key]) }}</RouterLink>
							<span v-else-if="kindOf(column) === 'id'" :class="styles.id">{{ column.prefix ?? "#" }}{{ text(row[column.key]) }}</span>
							<span v-else :class="[styles.lineTitle, isTextual(column) && styles.strong]">{{ text(row[column.key]) }}</span>
						</template>
					</div>
					<div :class="styles.meta"><template v-for="column in placed('meta')" :key="column.key"><template v-if="!isBlank(row[column.key])">
						<PropertyChips
							v-if="kindOf(column) === 'chips'"
							:class="styles.metaChips"
							:defs="defsOf(column)"
							:values="valuesOf(row[column.key])"
							:limit="column.limit ?? 6"
							avatars
						/>
						<span v-else-if="kindOf(column) === 'person' && actorOf(row[column.key])" :class="styles.metaCell">
							<template v-if="column.prefix">{{ column.prefix }}&nbsp;</template>
							<template v-if="nameOf(row[column.key])">{{ nameOf(row[column.key]) }}</template>
							<PersonDisplay v-else :did="actorOf(row[column.key])!.id" :agent="actorOf(row[column.key])!.agent" />
							<template v-if="actorOf(row[column.key])!.forWhom">
								&nbsp;for&nbsp;<PersonDisplay :did="actorOf(row[column.key])!.forWhom" />
							</template>
						</span>
						<span v-else-if="kindOf(column) === 'badge' && toneOf(column, row[column.key])" :class="toneBadge(toneOf(column, row[column.key]))">
							{{ column.prefix ? `${column.prefix} ` : "" }}{{ text(row[column.key]) }}
						</span>
						<span v-else-if="kindOf(column) === 'badge'" :class="styles.badge" :title="column.title">
							<Icon name="folder" :size="12" />{{ column.prefix ? `${column.prefix} ` : "" }}{{ text(row[column.key]) }}
						</span>
						<time
							v-else-if="kindOf(column) === 'date' && asTime(row[column.key]) !== null"
							:class="styles.metaCell"
							:datetime="new Date(asTime(row[column.key])!).toISOString()"
							:title="absoluteTime(asTime(row[column.key])!)"
						>{{ relativeTime(asTime(row[column.key])!) }}</time>
						<span v-else :class="styles.metaCell">{{ column.prefix ? `${column.prefix} ` : "" }}{{ text(row[column.key]) }}</span>
					</template></template></div>
					<span :class="styles.aside">
						<span v-if="hasPeople" :class="styles.people">
							<PersonAvatar v-for="person in peopleOf(row)" :key="person.key" :id="person.id" :role="person.title" />
							<span v-if="peopleOf(row).length === 0" :class="styles.nobody" title="Nobody" aria-hidden="true" />
						</span>
						<template v-for="column in placed('aside')" :key="column.key">
							<time
								v-if="kindOf(column) === 'date' && asTime(row[column.key]) !== null"
								:class="styles.asideTime"
								:datetime="new Date(asTime(row[column.key])!).toISOString()"
								:title="absoluteTime(asTime(row[column.key])!)"
							>{{ relativeTime(asTime(row[column.key])!) }}</time>
							<span v-else-if="!isBlank(row[column.key])">{{ text(row[column.key]) }}</span>
						</template>
					</span>
				</li>
			</ul>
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
								(kindOf(column) === 'number' || kindOf(column) === 'id') && styles.number,
								kindOf(column) === 'date' && styles.time,
								(kindOf(column) === 'badge' || kindOf(column) === 'icon') && styles.narrow,
							]"
						>
							<template v-if="column.key === linkColumn && hrefOf(row)">
								<RouterLink :to="hrefOf(row)!" :class="styles.title">{{ text(row[column.key]) }}</RouterLink>
							</template>
							<span v-else-if="kindOf(column) === 'badge'" :class="toneOf(column, row[column.key]) ? toneBadge(toneOf(column, row[column.key])) : badge()">{{ text(row[column.key]) }}</span>
							<Icon
								v-else-if="kindOf(column) === 'icon'"
								:name="iconFor(column.icons?.[String(row[column.key])])"
								:class="toneOf(column, row[column.key]) ? toneText[toneOf(column, row[column.key])!] : undefined"
								:label="text(row[column.key])"
							/>
							<PropertyChips
								v-else-if="kindOf(column) === 'chips'"
								:defs="defsOf(column)"
								:values="valuesOf(row[column.key])"
								:limit="column.limit ?? 6"
							/>
							<template v-else-if="kindOf(column) === 'person' && nameOf(row[column.key])">{{ nameOf(row[column.key]) }}</template>
							<PersonDisplay
								v-else-if="kindOf(column) === 'person' && actorOf(row[column.key])"
								:did="actorOf(row[column.key])!.id"
								:agent="actorOf(row[column.key])!.agent"
							/>
							<time
								v-else-if="kindOf(column) === 'date' && asTime(row[column.key]) !== null"
								:datetime="new Date(asTime(row[column.key])!).toISOString()"
								:title="absoluteTime(asTime(row[column.key])!)"
							>{{ relativeTime(asTime(row[column.key])!) }}</time>
							<template v-else-if="kindOf(column) === 'id'">{{ column.prefix ?? "#" }}{{ text(row[column.key]) }}</template>
							<template v-else-if="kindOf(column) === 'number' && typeof row[column.key] === 'number'">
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
			<Button size="sm" variant="ghost" :loading="loadingMore" icon="arrow-down" @click="more">Load more</Button>
		</div>
	</div>
</template>
