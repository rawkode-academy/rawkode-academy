<script setup lang="ts">
/** A collection of Markdown folders at one snapshot of the repository's default branch. */
import { computed, ref, shallowRef, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { ApiError } from "../../lib/api.ts";
import { client } from "../../lib/client.ts";
import { repoParams, unscope } from "../../lib/paths.ts";
import { useResource } from "../../lib/resource.ts";
import type { NodeOf } from "../../lib/tartan-ui.ts";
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
const group = computed(() => props.node.collections.find(c => c.path === route.query.collection)
	?? props.node.collections[0]);
watch(group, () => { filter.value = ""; });

const head = useResource(async signal => (await client.code.refs(ui.org, repo.value, signal)).head,
	[() => ui.org, () => ui.repo]);
const sha = computed(() => head.data.value?.sha);

// Only use repository-relative paths. Query parameters select entries from
// listings, never a path to fetch directly.
const segment = (name: string) => !!name && name !== "." && name !== ".." && !/[\\/\x00-\x1f]/.test(name);
const entries = async (path: string, signal: AbortSignal) => {
	if (!sha.value || !path.split("/").every(segment)) return [];
	const tree = await client.code.tree(ui.org, repo.value, sha.value, path, signal);
	return tree.entries.filter(e => segment(e.name)).sort((a, b) => a.name.localeCompare(b.name));
};
const folders = useResource(async signal => {
	const c = group.value;
	if (!c) return [];
	try {
		const names = (await entries(c.path, signal)).filter(e => e.type === "tree" && e.name !== c.exclude)
			.map(e => e.name);
		return c.newestFirst ? names.reverse() : names;
	} catch (error) {
		if (error instanceof ApiError && error.status === 404) return [];
		throw error;
	}
}, [sha, group]);
const names = computed(() => folders.data.value ?? []);
const label = (name: string) => name.replace(/^(\d{4}-\d{2}-\d{2})-/, "$1 · ").replace(/(?<!\d)-|-(?!\d)|_/g, " ");
const fileLabel = (name: string) => {
	const parts = name.split("/");
	return parts.length === 3 ? label(parts[1]!) : name.replace(/\.md$/i, "");
};
const visible = computed(() => names.value.filter(name =>
	label(name).toLowerCase().includes(label(filter.value.trim()).toLowerCase())));
const folder = computed(() => route.query.folder == null ? names.value[0]
	: names.value.find(name => name === route.query.folder));
const directory = computed(() => folder.value && group.value ? group.value.path + "/" + folder.value : "");

const files = useResource(async signal => {
	const c = group.value;
	if (!directory.value || !c) return [];
	const listing = await entries(directory.value, signal);
	const paths = listing.filter(e => e.type === "blob" && /\.md$/i.test(e.name)).map(e => e.name);
	const nested = c.nested;
	if (nested && segment(nested.index) && listing.some(e => e.type === "tree" && e.name === nested.path)) {
		const children = await entries(directory.value + "/" + nested.path, signal);
		for (const child of children) {
			if (child.type === "tree") paths.push(nested.path + "/" + child.name + "/" + nested.index);
		}
	}
	return paths.sort((a, b) => Number(b === c.index) - Number(a === c.index));
}, [sha, directory]);
const file = computed(() => route.query.file == null ? files.data.value?.[0]
	: files.data.value?.find(name => name === route.query.file));
const path = computed(() => file.value ? directory.value + "/" + file.value : "");
const blob = useResource(signal => path.value && sha.value
	? client.code.blob(ui.org, repo.value, sha.value, path.value, signal)
	: Promise.resolve(null), [sha, path]);

const link = (collection: string, folder?: string, file?: string) => ({
	path: route.path, query: { ...route.query, collection, folder, file },
});
const reader = ref<HTMLElement>();
const headings = shallowRef<HTMLElement[]>([]);
watch([reader, blob.data], () => {
	headings.value = Array.from(reader.value?.querySelectorAll<HTMLElement>("h2,h3,h4") ?? []);
}, { flush: "post" });
const jump = (event: Event) => {
	const select = event.target as HTMLSelectElement;
	const heading = headings.value[select.selectedIndex - 1];
	if (heading) {
		heading.tabIndex = -1;
		heading.focus({ preventScroll: true });
		heading.scrollIntoView({ block: "center" });
	}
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
				:data-current="group === c" :aria-current="group === c ? 'page' : 'false'">{{ c.label }}</RouterLink>
		</nav>
		<span v-if="head.data.value" :class="[muted, css({ ml: 'auto', display: 'flex', alignItems: 'center', gap: '1.5' })]"><Icon name="branch" :size="14" /> {{ head.data.value.name }} · {{ sha?.slice(0, 7) }}</span>
	</header>
	<ProblemAlert v-if="head.error.value" :error="head.error.value" @retry="head.reload()" />
	<ProblemAlert v-else-if="folders.error.value" :error="folders.error.value" @retry="folders.reload()" />
	<Skeleton v-else-if="head.loading.value || folders.loading.value" :rows="4" />
	<p v-else-if="!names.length || !group" :class="panel">No documents found in {{ group?.path }} on the default branch.</p>
	<div v-else :class="layout">
		<aside :class="sidebar">
			<input v-model="filter" type="search" :class="control" :placeholder="'Filter ' + group.label.toLowerCase()"
				:aria-label="'Filter ' + group.label.toLowerCase()" />
			<div :class="[row, muted, css({ justifyContent: 'space-between', px: '3', mt: '2' })]">
				<span>{{ group.label }}</span>
				<span aria-live="polite">{{ filter ? visible.length + " / " : "" }}{{ names.length }}</span>
			</div>
			<nav :aria-label="group.label" :class="css({ maxH: { base: '12rem', md: '70vh' }, overflowY: 'auto' })">
				<RouterLink v-for="name in visible" :key="name" :to="link(group.path, name)" :class="item"
					:data-current="folder === name" :aria-current="folder === name ? 'page' : 'false'">
					<Icon :name="group.nested ? 'folder' : 'file'" :size="15" />
					<span>{{ label(name) }}</span>
				</RouterLink>
				<p v-if="!visible.length" :class="muted">No matching folders.</p>
			</nav>
		</aside>
		<article :class="panel">
			<p v-if="!folder">Folder unavailable. Choose another from the list.</p>
			<ProblemAlert v-else-if="files.error.value" :error="files.error.value" @retry="files.reload()" />
			<Skeleton v-else-if="files.loading.value" :rows="3" />
			<template v-else>
				<nav v-if="(files.data.value?.length ?? 0) > 1" :class="row" aria-label="Documents">
					<RouterLink v-for="name in files.data.value" :key="name" :to="link(group.path, folder, name)"
						:class="item" :data-current="file === name" :aria-current="file === name ? 'page' : 'false'">
						<Icon v-if="name.includes('/')" name="change" :size="14" />
						{{ fileLabel(name) }}
					</RouterLink>
				</nav>
				<p v-if="!file">No matching Markdown document in {{ directory }}.</p>
				<template v-else>
					<div :class="row">
						<RouterLink v-if="sha" :class="[muted, css({ color: 'accent.fg', mr: 'auto' })]"
							:to="{ name: 'code-blob', params: { ...repoParams(ui.org, repo), rest: [sha, ...path.split('/')] } }">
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
