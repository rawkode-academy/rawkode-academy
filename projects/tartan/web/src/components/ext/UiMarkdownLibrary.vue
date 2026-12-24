<script setup lang="ts">
/**
 * A collection of Markdown folders at one snapshot of the repository's default branch, with
 * optional folders that open pull requests (or branches) propose, checklist progress, and an
 * outline of one section's headings across folders. Without any of its own it can list the
 * projects that have some.
 */
import { computed, ref, shallowRef, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { ApiError } from "../../lib/api.ts";
import { client, registry } from "../../lib/client.ts";
import { basePath, entityPath } from "../../lib/contributions.ts";
import { repoParams, scopeOf, unscope } from "../../lib/paths.ts";
import { compareProjects, projectLabel } from "../../lib/projects.ts";
import { useResource } from "../../lib/resource.ts";
import { headingText, mapLimit, sectionHeadings, taskProgress } from "../../lib/markdown-library.ts";
import type { MarkdownCollection, NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import MarkdownView from "../issues/MarkdownView.vue";
import Icon from "../ui/Icon.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";

const props = defineProps<{ node: NodeOf<"markdownLibrary"> }>();
const ui = useUiContext();
const route = useRoute();
// Collection paths already include the project root. Git reads use the parent repository.
const repo = computed(() => unscope(ui.repo).repo);
const filter = ref("");
const outlineOpen = computed(() => !!props.node.outline && route.query.outline != null);
const group = computed(() => props.node.collections.find(c => c.path === route.query.collection)
	?? props.node.collections[0]);
watch([group, outlineOpen], () => { filter.value = ""; });

const head = useResource(async signal => (await client.code.refs(ui.org, repo.value, signal)).head,
	[() => ui.org, () => ui.repo]);
const sha = computed(() => head.data.value?.sha);

/** Branches searched for folders that the default branch does not have yet. */
const BRANCHES = 50;
/** Concurrent Git reads for listings across branches and folders. */
const PARALLEL = 6;

// Only use repository-relative paths. Query parameters select entries from
// listings, never a path to fetch directly.
const segment = (name: string) => !!name && name !== "." && name !== ".." && !/[\\/\x00-\x1f]/.test(name);
const entries = async (at: string, path: string, signal: AbortSignal) => {
	if (!path.split("/").every(segment)) return [];
	const tree = await client.code.tree(ui.org, repo.value, at, path, signal);
	return tree.entries.filter(e => segment(e.name)).sort((a, b) => a.name.localeCompare(b.name));
};
const missing = (error: unknown) => error instanceof ApiError && error.status === 404;
/** A collection's folder names at one commit; none when its directory is missing. */
const folderNames = async (c: MarkdownCollection, at: string, signal: AbortSignal) => {
	try {
		const names = (await entries(at, c.path, signal)).filter(e => e.type === "tree" && e.name !== c.exclude)
			.map(e => e.name);
		return c.newestFirst ? names.reverse() : names;
	} catch (error) {
		if (missing(error)) return [];
		throw error;
	}
};
/** Reads a text file, or null when it is missing, binary or too large. */
const text = async (at: string, path: string, signal: AbortSignal) => {
	try {
		return (await client.code.blob(ui.org, repo.value, at, path, signal)).contents ?? null;
	} catch (error) {
		if (missing(error)) return null;
		throw error;
	}
};

/** The entity, such as a pull request, that proposes a folder. */
interface Proposal { kind: string; id: string; title: string }
/** Where proposed folders are looked for: a branch, and what proposes to land it. */
interface Source { name: string; sha: string; proposal?: Proposal }
/** A folder on the default branch, or one that only an open branch has (`ref`). */
interface Item { name: string; ref?: string; sha: string; proposal?: Proposal }
const key = (i: Item) => i.ref ? i.name + "@" + i.ref : i.name;
const string = (value: unknown) => typeof value === "string" ? value : "";
/** The branches that may hold proposed folders. */
const sourcesOf = async (c: MarkdownCollection, signal: AbortSignal): Promise<Source[]> => {
	if (c.proposals) {
		const { tool, entity } = c.proposals;
		try {
			const { items = [] } = await ui.tool<{ items?: Record<string, unknown>[] }>(tool, {}, signal);
			return items.map(i => ({ name: string(i.ref), sha: string(i.sha),
				proposal: { kind: entity, id: String(i.id), title: string(i.title) } })).filter(i => i.name && i.sha);
		} catch (error) {
			if (signal.aborted) throw error;
			// Whatever lists them isn't installed or doesn't answer: the branches may still show some.
		}
	}
	if (!c.branches) return [];
	try {
		return (await client.code.listRefs(ui.org, repo.value, "branches", { n: BRANCHES }, signal)).refs;
	} catch (error) {
		if (signal.aborted) throw error;
		return [];
	}
};
const items = useResource(async signal => {
	const c = group.value;
	const base = sha.value;
	if (!c || !base) return [];
	const own = await folderNames(c, base, signal);
	const list: Item[] = own.map(name => ({ name, sha: base }));
	if (c.branches || c.proposals) {
		const others = (await sourcesOf(c, signal)).filter(b => b.name !== head.data.value?.name && b.sha !== base);
		const found = await mapLimit(others, PARALLEL, async b => {
			try {
				return (await folderNames(c, b.sha, signal)).filter(name => !own.includes(name))
					.map(name => ({ name, ref: b.name, sha: b.sha, proposal: b.proposal }));
			} catch (error) {
				if (signal.aborted) throw error;
				return [];
			}
		});
		list.push(...found.flat());
	}
	return list;
}, [sha, group]);
const all = computed(() => items.data.value ?? []);

// What proposes a folder belongs to the repository, also when this is a project's page.
watch(() => all.value.some(i => i.proposal), any => {
	if (any) void registry.ensure(ui.org, repo.value);
}, { immediate: true });
const proposalLink = (p: Proposal) => entityPath(registry.get(ui.org, repo.value), ui.org, repo.value, p.kind, p.id);

// A repository without documents of its own points to the projects that have some.
const elsewhere = useResource(async signal => {
	const holds = props.node.projects;
	const base = sha.value;
	if (!holds || !base || !items.data.value || items.data.value.length || unscope(ui.repo).project) return [];
	const own = await mapLimit(props.node.collections, PARALLEL, c => folderNames(c, base, signal));
	if (own.some(names => names.length)) return [];
	const projects = (await client.listProjects(ui.org, repo.value, signal)).filter(p => p.root).sort(compareProjects);
	const found = await mapLimit(projects, PARALLEL, async p => {
		try {
			return (await entries(base, p.root + "/" + holds, signal)).length > 0;
		} catch (error) {
			if (signal.aborted) throw error;
			return false;
		}
	});
	const having = projects.filter((_, i) => found[i]);
	// The addresses of their own pages, for those that have this extension.
	return Promise.all(having.map(async p => {
		const scope = scopeOf(repo.value, p.name);
		const installed = p.installations.some(i => i.extension_id === ui.extension);
		if (installed) await registry.ensure(ui.org, scope);
		return { name: p.name, label: projectLabel(p), root: p.root, to: installed
			? basePath(registry.get(ui.org, scope), ui.org, scope, ui.extension)
			: { name: "code-tree", params: { ...repoParams(ui.org, repo.value), rest: [base, ...p.root.split("/"), ...holds.split("/")] } } };
	}));
}, [items.data]);
const label = (name: string) => name.replace(/^(\d{4}-\d{2}-\d{2})-/, "$1 · ").replace(/(?<!\d)-|-(?!\d)|_/g, " ");
const fileLabel = (name: string) => {
	const parts = name.split("/");
	return parts.length === 3 ? label(parts[1]!) : name.replace(/\.md$/i, "");
};
const matches = (...texts: (string | undefined)[]) => {
	const want = label(filter.value.trim()).toLowerCase();
	return texts.some(t => t != null && label(t).toLowerCase().includes(want));
};
const visible = computed(() => all.value.filter(i => matches(i.name, i.ref, i.proposal?.title)));
const refQuery = computed(() => typeof route.query.ref === "string" ? route.query.ref : undefined);
const current = computed(() => route.query.folder == null ? all.value[0]
	: all.value.find(i => i.name === route.query.folder && i.ref === refQuery.value));
const folder = computed(() => current.value?.name);
/** The commit that the selected folder is read at. */
const at = computed(() => current.value?.sha);
const shown = computed(() => current.value?.ref ? { name: current.value.ref, sha: current.value.sha } : head.data.value);
const directory = computed(() => folder.value && group.value ? group.value.path + "/" + folder.value : "");

// Checklist progress per folder, read from the collection's `progress` file. Best effort.
const progress = useResource(async signal => {
	const c = group.value;
	const file = c?.progress;
	const list = all.value;
	if (!c || !file || !segment(file)) return new Map<string, Progress>();
	const counts = await mapLimit(list, PARALLEL, async i => {
		try {
			const source = await text(i.sha, c.path + "/" + i.name + "/" + file, signal);
			return source == null ? null : taskProgress(source);
		} catch (error) {
			if (signal.aborted) throw error;
			return null;
		}
	});
	return new Map(list.flatMap((i, k) => counts[k]?.total ? [[key(i), counts[k]!] as const] : []));
}, [all]);
type Progress = { done: number; total: number };
const progressOf = (i?: Item) => i ? progress.data.value?.get(key(i)) : undefined;
const progressLabel = (p: Progress) => `${p.done} of ${p.total} tasks done`;

const files = useResource(async signal => {
	const c = group.value;
	const commit = at.value;
	if (!directory.value || !c || !commit) return [];
	const listing = await entries(commit, directory.value, signal);
	const paths = listing.filter(e => e.type === "blob" && /\.md$/i.test(e.name)).map(e => e.name);
	const nested = c.nested;
	if (nested && segment(nested.index) && listing.some(e => e.type === "tree" && e.name === nested.path)) {
		const children = await entries(commit, directory.value + "/" + nested.path, signal);
		for (const child of children) {
			if (child.type === "tree") paths.push(nested.path + "/" + child.name + "/" + nested.index);
		}
	}
	return paths.sort((a, b) => Number(b === c.index) - Number(a === c.index));
}, [at, directory]);
const file = computed(() => route.query.file == null ? files.data.value?.[0]
	: files.data.value?.find(name => name === route.query.file));
const path = computed(() => file.value ? directory.value + "/" + file.value : "");
const blob = useResource(signal => path.value && at.value
	? client.code.blob(ui.org, repo.value, at.value, path.value, signal)
	: Promise.resolve(null), [at, path]);

// The outline: headings under one section of a file, across the folders of some collections,
// on the default branch.
interface Entry { collection: MarkdownCollection; name: string; headings: string[] }
const outline = useResource(async signal => {
	const o = props.node.outline;
	const base = sha.value;
	if (!o || !outlineOpen.value || !base || !segment(o.file)) return [];
	const sources = props.node.collections.filter(c => o.from.includes(c.path));
	const folders = (await Promise.all(sources.map(async collection =>
		(await folderNames(collection, base, signal)).map(name => ({ collection, name }))))).flat();
	const found = await mapLimit(folders, PARALLEL, async f => {
		const source = await text(base, f.collection.path + "/" + f.name + "/" + o.file, signal);
		return source == null ? [] : sectionHeadings(source, o.section);
	});
	return folders.map((f, i): Entry => ({ ...f, headings: found[i]! })).filter(f => f.headings.length);
}, [sha, outlineOpen]);
const outlined = computed(() => (outline.data.value ?? []).map(e => matches(e.name)
	? e
	: { ...e, headings: e.headings.filter(h => matches(h)) }).filter(e => e.headings.length));
const outlineCount = computed(() => outlined.value.reduce((n, e) => n + e.headings.length, 0));

const OWN = ["collection", "folder", "file", "ref", "heading", "outline"];
const go = (to: { collection?: string; folder?: string; ref?: string; file?: string; heading?: string; outline?: string }) => {
	const rest = Object.fromEntries(Object.entries(route.query).filter(([k]) => !OWN.includes(k)));
	return { path: route.path, query: { ...rest, ...to } };
};
const link = (collection: string, item?: Item, file?: string) =>
	go({ collection, folder: item?.name, ref: item?.ref, file });
const reader = ref<HTMLElement>();
const headings = shallowRef<HTMLElement[]>([]);
const focusHeading = (heading: HTMLElement) => {
	heading.tabIndex = -1;
	heading.focus({ preventScroll: true });
	heading.scrollIntoView({ block: "center" });
};
watch([reader, blob.data], () => {
	headings.value = Array.from(reader.value?.querySelectorAll<HTMLElement>("h2,h3,h4") ?? []);
	// A link from the outline names a heading to open at.
	const wanted = typeof route.query.heading === "string" ? headingText(route.query.heading) : "";
	const target = wanted && headings.value.find(h => headingText(h.textContent ?? "") === wanted);
	if (target) focusHeading(target);
}, { flush: "post" });
const jump = (event: Event) => {
	const select = event.target as HTMLSelectElement;
	const heading = headings.value[select.selectedIndex - 1];
	if (heading) focusHeading(heading);
	select.selectedIndex = 0;
};

const row = css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2" });
const muted = css({ color: "fg.muted", fontSize: "sm", overflowWrap: "anywhere" });
const control = css({
	bg: "bg.surface", color: "fg.default", borderWidth: "1px", borderColor: "border.default",
	borderRadius: "md", px: "3", py: "2", fontSize: "sm", maxW: "full", minW: "0",
});
const item = css({
	display: "flex", alignItems: "center", gap: "2", px: "3", py: "2", borderRadius: "md", fontSize: "sm", fontWeight: "medium",
	overflowWrap: "anywhere", color: "fg.muted", _hover: { bg: "bg.muted", color: "fg.default" },
	"&[data-current=true]": { color: "accent.fg", bg: "accent.subtle", fontWeight: "semibold" },
});
const layout = css({
	display: "grid", gridTemplateColumns: { base: "minmax(0, 1fr)", md: "16rem minmax(0, 1fr)" },
	gap: "6", alignItems: "start", mt: "4",
});
const sidebar = css({ position: { md: "sticky" }, top: "5rem", display: "grid", gap: "2", minW: "0" });
const panel = css({
	bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", borderRadius: "xl",
	p: { base: "4", lg: "6" }, minW: "0", overflowX: "auto", display: "grid", gap: "4",
	gridTemplateColumns: "minmax(0, 1fr)",
});
</script>

<template>
	<header :class="row">
		<h1 :class="css({ fontSize: 'xl', fontWeight: 'semibold', mr: '3' })">{{ node.title }}</h1>
		<nav :class="row" aria-label="Collections">
			<RouterLink v-for="c in node.collections" :key="c.path" :to="link(c.path)" :class="item"
				:data-current="!outlineOpen && group === c" :aria-current="!outlineOpen && group === c ? 'page' : 'false'">{{ c.label }}</RouterLink>
			<RouterLink v-if="node.outline" :to="go({ outline: '1' })" :class="item"
				:data-current="outlineOpen" :aria-current="outlineOpen ? 'page' : 'false'">{{ node.outline.label }}</RouterLink>
		</nav>
		<span v-if="shown && !outlineOpen" :class="[muted, css({ ml: 'auto', display: 'flex', alignItems: 'center', gap: '1.5' })]"><Icon name="branch" :size="14" /> {{ shown.name }} · {{ shown.sha.slice(0, 7) }}</span>
	</header>
	<ProblemAlert v-if="head.error.value" :error="head.error.value" @retry="head.reload()" />
	<template v-else-if="outlineOpen && node.outline">
		<ProblemAlert v-if="outline.error.value" :error="outline.error.value" @retry="outline.reload()" />
		<Skeleton v-else-if="head.loading.value || outline.loading.value" :rows="4" />
		<p v-else-if="!outline.data.value?.length" :class="[panel, css({ mt: '4' })]">No {{ node.outline.section.toLowerCase() }} found in {{ node.outline.file }} on the default branch.</p>
		<div v-else :class="[css({ display: 'grid', gap: '4', mt: '4' })]">
			<div :class="row">
				<input v-model="filter" type="search" :class="[control, css({ w: '20rem' })]" :placeholder="'Filter ' + node.outline.label.toLowerCase()"
					:aria-label="'Filter ' + node.outline.label.toLowerCase()" />
				<span :class="muted" aria-live="polite">{{ node.outline.label }}: {{ outlineCount }} · {{ head.data.value?.name }} · {{ sha?.slice(0, 7) }}</span>
			</div>
			<section v-for="e in outlined" :key="e.collection.path + '/' + e.name" :class="panel">
				<h2 :class="[row, css({ fontSize: 'md', fontWeight: 'semibold' })]">
					<RouterLink :to="go({ collection: e.collection.path, folder: e.name })" :class="css({ _hover: { color: 'accent.fg' } })">{{ label(e.name) }}</RouterLink>
					<span :class="[muted, css({ fontWeight: 'normal' })]">{{ e.collection.label }}</span>
				</h2>
				<ul :class="css({ display: 'grid', gap: '1' })">
					<li v-for="h in e.headings" :key="h">
						<RouterLink :to="go({ collection: e.collection.path, folder: e.name, file: node.outline.file, heading: h })"
							:class="item">{{ h }}</RouterLink>
					</li>
				</ul>
			</section>
			<p v-if="!outlined.length" :class="muted">No matching {{ node.outline.label.toLowerCase() }}.</p>
		</div>
	</template>
	<ProblemAlert v-else-if="items.error.value" :error="items.error.value" @retry="items.reload()" />
	<Skeleton v-else-if="head.loading.value || items.loading.value" :rows="4" />
	<Skeleton v-else-if="!all.length && elsewhere.loading.value" :rows="4" />
	<section v-else-if="elsewhere.data.value?.length" :class="[panel, css({ mt: '4' })]" aria-label="Projects">
		<p>This repository’s own documents are in its projects.</p>
		<ul :class="css({ display: 'grid', gap: '1' })">
			<li v-for="p in elsewhere.data.value" :key="p.name">
				<RouterLink :to="p.to" :class="item"><Icon name="folder" :size="15" /> {{ p.label }} <span :class="muted">{{ p.root }}</span></RouterLink>
			</li>
		</ul>
	</section>
	<p v-else-if="!all.length || !group" :class="panel">No documents found in {{ group?.path }} on the default branch{{ group?.proposals ? " or in open pull requests" : group?.branches ? " or open branches" : "" }}.</p>
	<div v-else :class="layout">
		<aside :class="sidebar">
			<input v-model="filter" type="search" :class="control" :placeholder="'Filter ' + group.label.toLowerCase()"
				:aria-label="'Filter ' + group.label.toLowerCase()" />
			<div :class="[row, muted, css({ justifyContent: 'space-between', px: '3', mt: '2' })]">
				<span>{{ group.label }}</span>
				<span aria-live="polite">{{ filter ? visible.length + " / " : "" }}{{ all.length }}</span>
			</div>
			<nav :aria-label="group.label" :class="css({ maxH: { base: '12rem', md: '70vh' }, overflowY: 'auto' })">
				<RouterLink v-for="i in visible" :key="key(i)" :to="link(group.path, i)" :class="item"
					:data-current="current === i" :aria-current="current === i ? 'page' : 'false'">
					<Icon :name="i.ref ? 'branch' : group.nested ? 'folder' : 'file'" :size="15" />
					<span :class="css({ display: 'grid', minW: '0', flex: '1' })">
						<span>{{ label(i.name) }}</span>
						<span v-if="i.ref" :class="[muted, css({ fontSize: 'xs', fontWeight: 'normal' })]" data-testid="proposed">{{ i.proposal ? `Proposed in ${i.proposal.id}` : `Proposed on ${i.ref}` }}</span>
					</span>
					<span v-if="progressOf(i)" :class="[muted, css({ fontSize: 'xs', fontVariantNumeric: 'tabular-nums' })]"
						:title="progressLabel(progressOf(i)!)" :aria-label="progressLabel(progressOf(i)!)">{{ progressOf(i)!.done }}/{{ progressOf(i)!.total }}</span>
				</RouterLink>
				<p v-if="!visible.length" :class="muted">No matching folders.</p>
			</nav>
		</aside>
		<article :class="panel">
			<p v-if="!folder">Folder unavailable. Choose another from the list.</p>
			<ProblemAlert v-else-if="files.error.value" :error="files.error.value" @retry="files.reload()" />
			<Skeleton v-else-if="files.loading.value" :rows="3" />
			<template v-else>
				<p v-if="current?.ref" :class="[muted, row]" data-testid="proposed-note">
					<template v-if="current.proposal">
						<Icon name="pull" :size="14" />
						<span>Proposed in
							<RouterLink v-if="proposalLink(current.proposal)" :to="proposalLink(current.proposal)!" :class="css({ color: 'accent.fg', textDecoration: 'underline' })">{{ current.proposal.title }} ({{ current.proposal.id }})</RouterLink>
							<template v-else>{{ current.proposal.title }} ({{ current.proposal.id }})</template>. Not on the default branch yet.</span>
					</template>
					<template v-else><Icon name="branch" :size="14" /> Proposed on {{ current.ref }}. Not on the default branch yet.</template>
				</p>
				<div v-if="progressOf(current)" :class="[row, muted]">
					<progress :value="progressOf(current)!.done" :max="progressOf(current)!.total"
						:class="css({ w: '10rem' })" :aria-label="progressLabel(progressOf(current)!)" />
					<span>{{ progressLabel(progressOf(current)!) }}</span>
				</div>
				<nav v-if="(files.data.value?.length ?? 0) > 1" :class="row" aria-label="Documents">
					<RouterLink v-for="name in files.data.value" :key="name" :to="link(group.path, current, name)"
						:class="item" :data-current="file === name" :aria-current="file === name ? 'page' : 'false'">
						<Icon v-if="name.includes('/')" name="change" :size="14" />
						{{ fileLabel(name) }}
					</RouterLink>
				</nav>
				<p v-if="!file">No matching Markdown document in {{ directory }}.</p>
				<template v-else>
					<div :class="row">
						<RouterLink v-if="at" :class="[muted, css({ color: 'accent.fg', mr: 'auto' })]"
							:to="{ name: 'code-blob', params: { ...repoParams(ui.org, repo), rest: [at, ...path.split('/')] } }">
							{{ path }}
						</RouterLink>
						<select v-if="headings.length" :class="[control, css({ w: '14rem' })]" aria-label="Jump to heading" @change="jump">
							<option>Jump to heading…</option>
							<option v-for="(h, i) in headings" :key="i">{{ h.tagName === "H4" ? "↳ " : "" }}{{ h.textContent }}</option>
						</select>
					</div>
					<ProblemAlert v-if="blob.error.value" :error="blob.error.value" @retry="blob.reload()" />
					<Skeleton v-else-if="blob.loading.value" :rows="4" />
					<p v-else-if="blob.data.value?.contents == null">This file is binary or too large to preview.</p>
					<div v-else ref="reader" :class="css({ maxW: '80ch', w: 'full', mx: 'auto' })">
						<MarkdownView :source="blob.data.value.contents" />
					</div>
				</template>
			</template>
		</article>
	</div>
</template>
