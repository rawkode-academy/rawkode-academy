<script lang="ts">
import type { DecisionRecord } from "../../lib/adr.ts";

interface Log { directory: string; records: DecisionRecord[] }

// Records are read once per commit and directory list, however often the page renders again.
const logs = new Map<string, Promise<Log | null>>();
</script>

<script setup lang="ts">
/**
 * Architecture decision records from one snapshot of the repository's default branch: a log
 * with each record's status, owners and date, filtered by status or a missing owner, and a
 * record's page with its relations to the others.
 */
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { css, cx } from "styled-system/css";
import {
	byNumber, findRecord, isRecordFile, parseDecision, relations,
} from "../../lib/adr.ts";
import { ApiError } from "../../lib/api.ts";
import { client } from "../../lib/client.ts";
import { repoParams, unscope } from "../../lib/paths.ts";
import { useResource } from "../../lib/resource.ts";
import type { NodeOf, Tone } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import MarkdownView from "../issues/MarkdownView.vue";
import Icon from "../ui/Icon.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";
import { toneBadge } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"decisionLog"> }>();
const ui = useUiContext();
// Paths already include the project root. Git reads use the parent repository.
const repo = computed(() => unscope(ui.repo).repo);

const head = useResource(async signal => (await client.code.refs(ui.org, repo.value, signal)).head,
	[() => ui.org, () => ui.repo]);
const sha = computed(() => head.data.value?.sha);

const segment = (name: string) => !!name && name !== "." && name !== ".." && !/[\\/\x00-\x1f]/.test(name);

const readLog = async (sha: string, signal: AbortSignal): Promise<Log | null> => {
	for (const directory of props.node.paths) {
		if (!directory.split("/").every(segment)) continue;
		let entries;
		try {
			entries = (await client.code.tree(ui.org, repo.value, sha, directory, signal)).entries;
		} catch (error) {
			if (error instanceof ApiError && error.status === 404) continue;
			throw error;
		}
		const files = entries.filter(e => e.type === "blob" && segment(e.name) && isRecordFile(e.name)).map(e => e.name);
		const records: DecisionRecord[] = [];
		// A few reads at a time keep a long log from flooding the API.
		for (let i = 0; i < files.length; i += 8) {
			const batch = await Promise.all(files.slice(i, i + 8).map(async file => {
				const blob = await client.code.blob(ui.org, repo.value, sha, `${directory}/${file}`, signal);
				return blob.contents == null ? null : parseDecision(file, blob.contents);
			}));
			records.push(...batch.filter((r): r is DecisionRecord => r !== null));
		}
		return { directory, records: records.sort(byNumber) };
	}
	return null;
};

const log = useResource(async () => {
	if (!sha.value) return null;
	const key = `${ui.org}/${repo.value}@${sha.value}:${props.node.paths.join("\u0000")}`;
	let pending = logs.get(key);
	if (!pending) {
		// Not cancelled with this view: another view of the same commit reuses the read.
		pending = readLog(sha.value, new AbortController().signal);
		if (logs.size > 20) logs.delete(logs.keys().next().value!);
		logs.set(key, pending);
		pending.catch(() => logs.delete(key));
	}
	return pending;
}, [sha, () => props.node.paths.join("\u0000")]);
const records = computed(() => log.data.value?.records ?? []);

// Statuses: the installation's vocabulary in order, then any others the records use.
const known = computed(() => new Map(props.node.statuses.map(s => [s.value, s])));
const statusTone = (status?: string): Tone => (status && known.value.get(status)?.tone) || "neutral";
const statusLabel = (r: DecisionRecord) =>
	(r.status && known.value.get(r.status)?.label) ?? r.statusText ?? "No status";
const unowned = (r: DecisionRecord) => !!props.node.requireOwner && r.owners.length === 0;

const counts = computed(() => {
	const counts = new Map<string, number>();
	for (const r of records.value) counts.set(r.status ?? "", (counts.get(r.status ?? "") ?? 0) + 1);
	return counts;
});
const chips = computed(() => {
	const listed = props.node.statuses.filter(s => counts.value.has(s.value))
		.map(s => ({ value: s.value, label: s.label, tone: s.tone ?? "neutral", count: counts.value.get(s.value)! }));
	const other = records.value.filter(r => !r.status || !known.value.has(r.status)).length;
	if (other) listed.push({ value: "?", label: "Other", tone: "neutral", count: other });
	return listed;
});
const unownedCount = computed(() => records.value.filter(unowned).length);

const query = ref("");
const status = ref<string | null>(null);
const missingOwner = ref(false);
const visible = computed(() => {
	const q = query.value.trim().toLowerCase();
	return records.value.filter(r => {
		if (status.value === "?" ? r.status && known.value.has(r.status) : status.value && r.status !== status.value) return false;
		if (missingOwner.value && !unowned(r)) return false;
		if (!q) return true;
		const number = /^(?:adr-?)?0*(\d+)$/.exec(q);
		if (number && r.number === Number(number[1])) return true;
		return [r.title, r.file, ...r.owners, ...r.tags].some(v => v.toLowerCase().includes(q));
	});
});

const id = (r: DecisionRecord) => (r.number == null ? r.slug : `ADR-${String(r.number).padStart(4, "0")}`);
// A record's page is its number when that is unique, else its file name.
const href = (r: DecisionRecord) => {
	const key = r.number != null && records.value.filter(o => o.number === r.number).length === 1 ? `${r.number}` : r.slug;
	const resolved = ui.link(key);
	return resolved && "to" in resolved ? resolved.to : ui.base;
};
const home = computed(() => ui.base);

const selected = computed(() => props.node.selected ? findRecord(records.value, props.node.selected) : undefined);
const related = computed(() => selected.value ? relations(records.value, selected.value) : []);
const supersededBy = computed(() => related.value.filter(r => r.relation === "superseded by"));
// "Superseded by" leads the page as a notice, so the list holds the other relations.
const otherRelations = computed(() => related.value.filter(r => r.relation !== "superseded by"));
const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
const neighbours = computed(() => {
	const i = selected.value ? records.value.indexOf(selected.value) : -1;
	return { previous: i > 0 ? records.value[i - 1] : undefined, next: i >= 0 ? records.value[i + 1] : undefined };
});
// The page shows the title, so the record's own first heading is dropped.
const body = computed(() => selected.value?.body.replace(/^\s*#\s+[^\n]*\n?/, "") ?? "");
const sourcePath = computed(() => log.data.value && selected.value ? `${log.data.value.directory}/${selected.value.file}` : "");

const row = css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2" });
const muted = css({ color: "fg.muted", fontSize: "sm", overflowWrap: "anywhere" });
const mono = css({ fontFamily: "mono", fontSize: "sm", color: "fg.muted", whiteSpace: "nowrap" });
const control = css({
	bg: "bg.surface", color: "fg.default", borderWidth: "1px", borderColor: "border.default",
	borderRadius: "md", px: "3", py: "2", fontSize: "sm", minW: "0", flex: "1 1 14rem", maxW: "24rem",
});
const chip = css({
	display: "inline-flex", alignItems: "center", gap: "1.5", px: "2.5", py: "1", borderRadius: "full", fontSize: "sm",
	borderWidth: "1px", borderColor: "border.default", color: "fg.muted", cursor: "pointer", bg: "bg.surface",
	_hover: { color: "fg.default", bg: "bg.muted" },
	"&[aria-pressed=true]": { color: "accent.fg", bg: "accent.subtle", borderColor: "accent.fg", fontWeight: "semibold" },
});
const panel = css({
	bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", borderRadius: "xl", minW: "0", overflowX: "auto",
});
const table = css({
	w: "full", borderCollapse: "collapse", fontSize: "sm",
	"& th": { textAlign: "left", fontWeight: "medium", color: "fg.muted", px: "4", py: "2.5", borderBottomWidth: "1px", borderColor: "border.default", whiteSpace: "nowrap" },
	"& td": { px: "4", py: "3", borderBottomWidth: "1px", borderColor: "border.subtle", verticalAlign: "top" },
	"& tr:last-child td": { borderBottomWidth: 0 },
	"& tbody tr:hover": { bg: "bg.muted" },
});
const titleLink = css({ fontWeight: "medium", color: "fg.default", _hover: { color: "accent.fg", textDecoration: "underline" } });
const warn = css({ color: "warning.fg", display: "inline-flex", alignItems: "center", gap: "1" });
const notice = css({
	display: "flex", gap: "2", alignItems: "flex-start", borderRadius: "lg", px: "4", py: "3", fontSize: "sm",
	borderWidth: "1px", borderColor: "border.default", bg: "bg.subtle",
});
const link = css({ color: "accent.fg", _hover: { textDecoration: "underline" } });
</script>

<template>
	<header :class="row">
		<h1 :class="css({ fontSize: 'xl', fontWeight: 'semibold', mr: '3' })">
			<RouterLink v-if="selected" :to="home" :class="link">{{ node.title }}</RouterLink>
			<template v-else>{{ node.title }}</template>
		</h1>
		<RouterLink v-if="log.data.value && sha" :class="[muted, link]"
			:to="{ name: 'code-tree', params: { ...repoParams(ui.org, repo), rest: [sha, ...log.data.value.directory.split('/')] } }">
			{{ log.data.value.directory }}
		</RouterLink>
		<span v-if="head.data.value" :class="[muted, css({ ml: 'auto', display: 'flex', alignItems: 'center', gap: '1.5' })]">
			<Icon name="branch" :size="14" /> {{ head.data.value.name }} · {{ sha?.slice(0, 7) }}
		</span>
	</header>

	<ProblemAlert v-if="head.error.value" :error="head.error.value" @retry="head.reload()" />
	<ProblemAlert v-else-if="log.error.value" :error="log.error.value" @retry="log.reload()" />
	<Skeleton v-else-if="head.loading.value || log.loading.value || (sha && log.data.value === undefined)" :rows="5" />
	<div v-else-if="!log.data.value || !records.length" :class="[panel, css({ p: '6', display: 'grid', gap: '3', mt: '4' })]">
		<p>No decision records on the default branch.</p>
		<p :class="muted">
			Looked in {{ node.paths.join(", ") }}. Add a numbered Markdown file such as
			<code>{{ node.paths[0] }}/0001-record-architecture-decisions.md</code> with a status, owners and a date:
		</p>
		<pre :class="css({ bg: 'bg.subtle', p: '3', borderRadius: 'md', fontSize: 'sm', overflowX: 'auto' })">---
status: accepted
date: {{ new Date().toISOString().slice(0, 10) }}
decision-makers: [your-name]
---
# Record architecture decisions</pre>
	</div>

	<!-- One record -->
	<template v-else-if="node.selected">
		<p v-if="!selected" :class="[panel, css({ p: '6', mt: '4' })]">
			No decision record {{ node.selected }}. <RouterLink :to="home" :class="link">See all decisions</RouterLink>.
		</p>
		<article v-else :class="css({ display: 'grid', gap: '4', mt: '4', minW: '0' })">
			<div :class="css({ display: 'grid', gap: '2' })">
				<span :class="mono">{{ id(selected) }}</span>
				<h2 :class="css({ fontSize: '2xl', fontWeight: 'semibold', lineHeight: 'tight' })">{{ selected.title }}</h2>
				<dl :class="[row, css({ gap: '4', fontSize: 'sm', '& dt': { srOnly: true } })]">
					<dt>Status</dt>
					<dd><span :class="toneBadge(statusTone(selected.status))" :title="selected.statusText">{{ statusLabel(selected) }}</span></dd>
					<dt>Owners</dt>
					<dd v-if="selected.owners.length" :class="row"><Icon name="user" :size="14" /> {{ selected.owners.join(", ") }}</dd>
					<dd v-else :class="unowned(selected) ? warn : muted"><Icon name="user" :size="14" /> No owner</dd>
					<dt>Date</dt>
					<dd v-if="selected.date" :class="[row, muted]"><Icon name="calendar" :size="14" /> <time :datetime="selected.date">{{ selected.date }}</time></dd>
					<template v-if="selected.tags.length">
						<dt>Tags</dt>
						<dd :class="row"><span v-for="tag in selected.tags" :key="tag" :class="toneBadge('muted')">{{ tag }}</span></dd>
					</template>
				</dl>
			</div>

			<div v-if="supersededBy.length" :class="notice" role="status">
				<Icon name="info" :size="16" />
				<span>
					Superseded by
					<template v-for="(r, i) in supersededBy" :key="r.record.file">
						{{ i ? ", " : "" }}<RouterLink :to="href(r.record)" :class="link">{{ id(r.record) }} {{ r.record.title }}</RouterLink>
					</template>.
				</span>
			</div>
			<div v-if="unowned(selected)" :class="notice" role="status">
				<Icon name="alert" :size="16" />
				<span>This decision names no owner. Add <code>decision-makers</code> to its front matter so people know who to ask.</span>
			</div>
			<div v-if="selected.status && !known.has(selected.status)" :class="notice" role="status">
				<Icon name="info" :size="16" />
				<span>“{{ selected.statusText }}” is not one of this repository's statuses ({{ node.statuses.map(s => s.label).join(", ") }}).</span>
			</div>

			<section v-if="otherRelations.length" aria-label="Related decisions" :class="css({ display: 'grid', gap: '1' })">
				<p v-for="r in otherRelations" :key="r.relation + r.record.file" :class="row">
					<span :class="[muted, css({ minW: '8rem' })]">{{ sentence(r.relation) }}</span>
					<RouterLink :to="href(r.record)" :class="link">{{ id(r.record) }} {{ r.record.title }}</RouterLink>
					<span :class="toneBadge(statusTone(r.record.status))">{{ statusLabel(r.record) }}</span>
				</p>
			</section>

			<div :class="[panel, css({ p: { base: '4', lg: '6' }, display: 'grid', gap: '4' })]">
				<RouterLink v-if="sha" :class="[muted, link]"
					:to="{ name: 'code-blob', params: { ...repoParams(ui.org, repo), rest: [sha, ...sourcePath.split('/')] } }">
					{{ sourcePath }}
				</RouterLink>
				<div :class="css({ maxW: '80ch', w: 'full' })">
					<MarkdownView :source="body" />
				</div>
			</div>

			<nav :class="[row, css({ justifyContent: 'space-between' })]" aria-label="Neighbouring decisions">
				<RouterLink v-if="neighbours.previous" :to="href(neighbours.previous)" :class="[link, row]">
					<Icon name="arrow-left" :size="14" /> {{ id(neighbours.previous) }}
				</RouterLink>
				<span v-else />
				<RouterLink v-if="neighbours.next" :to="href(neighbours.next)" :class="[link, row]">
					{{ id(neighbours.next) }} <Icon name="chevron-right" :size="14" />
				</RouterLink>
			</nav>
		</article>
	</template>

	<!-- The log -->
	<template v-else>
		<div :class="[row, css({ mt: '4', gap: '3' })]">
			<input v-model="query" type="search" :class="control" placeholder="Filter by title, number, owner or tag"
				aria-label="Filter decisions" />
			<div :class="row" role="group" aria-label="Status">
				<button type="button" :class="chip" :aria-pressed="status === null" @click="status = null">
					All <span :class="muted">{{ records.length }}</span>
				</button>
				<button v-for="c in chips" :key="c.value" type="button" :class="chip" :aria-pressed="status === c.value"
					@click="status = status === c.value ? null : c.value">
					{{ c.label }} <span :class="muted">{{ c.count }}</span>
				</button>
				<button v-if="unownedCount" type="button" :class="cx(chip, warn)" :aria-pressed="missingOwner"
					@click="missingOwner = !missingOwner">
					<Icon name="alert" :size="13" /> No owner <span>{{ unownedCount }}</span>
				</button>
			</div>
		</div>
		<div :class="[panel, css({ mt: '3' })]">
			<table :class="table">
				<thead>
					<tr><th scope="col">Record</th><th scope="col">Decision</th><th scope="col">Status</th><th scope="col">Owner</th><th scope="col">Date</th></tr>
				</thead>
				<tbody>
					<tr v-for="r in visible" :key="r.file">
						<td :class="mono">{{ id(r) }}</td>
						<td>
							<RouterLink :to="href(r)" :class="titleLink">{{ r.title }}</RouterLink>
							<span v-for="tag in r.tags" :key="tag" :class="[toneBadge('muted'), css({ ml: '2' })]">{{ tag }}</span>
						</td>
						<td><span :class="toneBadge(statusTone(r.status))" :title="r.statusText">{{ statusLabel(r) }}</span></td>
						<td>
							<span v-if="r.owners.length">{{ r.owners.join(", ") }}</span>
							<span v-else :class="unowned(r) ? warn : muted"><Icon v-if="unowned(r)" name="alert" :size="13" /> None</span>
						</td>
						<td :class="mono"><time v-if="r.date" :datetime="r.date">{{ r.date }}</time></td>
					</tr>
					<tr v-if="!visible.length"><td colspan="5" :class="muted">No matching decisions.</td></tr>
				</tbody>
			</table>
		</div>
	</template>
</template>
