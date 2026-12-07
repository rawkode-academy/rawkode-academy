<script setup lang="ts">
/**
 * A repository's files at a ref: `-/tree/<ref>/<path>` lists a directory, `-/blob/<ref>/<path>`
 * shows a file. The address is resolved by the forge (a branch name may hold slashes), then
 * every read names the commit it resolved to. Pierre's file tree sits beside the page and
 * loads directories as they open.
 */
import { computed, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { button, card } from "styled-system/recipes";
import CodeFile from "../components/code/CodeFile.vue";
import CodeTree from "../components/code/CodeTree.vue";
import RefPicker from "../components/code/RefPicker.vue";
import ExtSlot from "../components/ext/ExtSlot.vue";
import ExtView from "../components/ext/ExtView.vue";
import MarkdownView from "../components/issues/MarkdownView.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { client } from "../lib/client.ts";
import {
	crumbs,
	formatBytes,
	parentOf,
	shortChange,
	treePaths,
	type Blob,
	type Resolved,
	type TreeListing,
} from "../lib/code.ts";
import type { ViewContext } from "../lib/contributions.ts";
import { globMatches } from "../lib/glob.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { relativeTime } from "../lib/time.ts";
import { repoParams } from "../lib/paths.ts";

const { org, repo, contributions } = useRepo();
const RENDERER = "file.renderer:";
const route = useRoute();
const router = useRouter();

const mode = computed<"tree" | "blob">(() => (route.name === "code-blob" ? "blob" : "tree"));
const rest = computed(() => {
	const value = route.params.rest;
	return (Array.isArray(value) ? value.join("/") : value ?? "").replace(/^\/+|\/+$/g, "");
});
const selectedLine = computed(() => {
	const line = Number(route.query.L);
	return Number.isInteger(line) && line > 0 ? line : null;
});

interface Page {
	at: Resolved;
	/** Every directory listed for the tree: the root and the page's ancestors. */
	paths: string[];
	expanded: string[];
	listing?: TreeListing;
	blob?: Blob;
}

const page = useResource<Page | null>(async (signal) => {
	const at = await client.code.resolve(org.value, repo.value, rest.value, signal);
	const isBlob = mode.value === "blob";
	// The directories to list: the root, and each directory on the way to the page.
	const dirs = [""];
	const parts = at.path.split("/").filter(Boolean);
	const depth = isBlob ? parts.length - 1 : parts.length;
	for (let i = 1; i <= depth; i++) dirs.push(parts.slice(0, i).join("/"));
	const [listings, blob] = await Promise.all([
		Promise.all(dirs.map((dir) => client.code.tree(org.value, repo.value, at.sha, dir, signal))),
		isBlob ? client.code.blob(org.value, repo.value, at.sha, at.path, signal) : Promise.resolve(undefined),
	]);
	const paths = listings.flatMap((listing, i) => treePaths(dirs[i] ?? "", listing.entries));
	return {
		at,
		paths,
		expanded: dirs.slice(1).map((dir) => `${dir}/`),
		listing: isBlob ? undefined : listings.at(-1),
		blob,
	};
}, [org, repo, rest, mode]);

// An empty repository answers 404 to resolve; tell it from a missing path by asking for its head.
const head = useResource((signal) => client.code.refs(org.value, repo.value, signal), [org, repo]);
const empty = computed(() => head.data.value?.head === null);

/** The tree keeps its rows while the commit stays the same. */
const treeKey = computed(() => page.data.value?.at.sha ?? "");
const treePathsState = ref<string[]>([]);
watch(() => page.data.value, (value) => {
	if (!value) return;
	treePathsState.value = value.paths;
});

const refName = computed(() => page.data.value?.at.ref ?? "");
const here = computed(() => page.data.value?.at.path ?? "");
const link = (kind: "tree" | "blob", path: string) => ({
	name: kind === "tree" ? "code-tree" : "code-blob",
	params: { ...repoParams(org.value, repo.value), rest: [refName.value, ...path.split("/").filter(Boolean)] },
});
const selected = computed(() => {
	const path = here.value;
	if (!path) return null;
	return mode.value === "tree" ? `${path}/` : path;
});

const loadDir = async (dir: string) => {
	const sha = page.data.value?.at.sha;
	if (!sha) return [];
	const path = dir.replace(/\/$/, "");
	const listing = await client.code.tree(org.value, repo.value, sha, path);
	return treePaths(path, listing.entries);
};

const open = (path: string) => {
	const isDir = path.endsWith("/");
	void router.push(link(isDir ? "tree" : "blob", path.replace(/\/$/, "")));
};

const switchRef = (name: string) => {
	void router.push({
		name: mode.value === "blob" ? "code-blob" : "code-tree",
		params: { ...repoParams(org.value, repo.value), rest: [name, ...here.value.split("/").filter(Boolean)] },
	});
};

const selectLine = (line: number) => {
	void router.replace({ query: { ...route.query, L: String(line) } });
};

const isMarkdown = computed(() => /\.(md|markdown)$/i.test(page.data.value?.blob?.name ?? ""));

/** Extensions' renderers for this file: `file.renderer:<glob>` contributions whose glob matches. */
const renderers = computed(() => {
	const blob = page.data.value?.blob;
	if (!blob || blob.contents === undefined) return [];
	return (contributions.value?.contributions ?? []).filter(
		(c) => c.slot.startsWith(RENDERER) && globMatches(c.slot.slice(RENDERER.length), blob.path),
	);
});
/** The ways to view the file: each renderer, a Markdown preview, and the source. */
const viewers = computed(() => [
	...renderers.value.map((c) => ({ key: `${c.extension}/${c.id}`, label: c.title ?? c.extensionName, contribution: c })),
	...(isMarkdown.value ? [{ key: "preview", label: "Preview", contribution: undefined }] : []),
	{ key: "code", label: "Code", contribution: undefined },
]);
const chosen = ref<string | null>(null);
watch(() => page.data.value?.blob?.path, () => (chosen.value = null));
const viewer = computed(() => viewers.value.find((v) => v.key === chosen.value) ?? viewers.value[0]!);
/** What a file's renderers and decorators are told the page shows. */
const fileView = computed<ViewContext>(() => ({ ref: page.data.value?.at.sha, path: page.data.value?.blob?.path }));
const rawUrl = computed(() => {
	const value = page.data.value;
	return value?.blob ? client.code.rawUrl(org.value, repo.value, value.at.sha, value.blob.path) : "";
});
const historyLink = computed(() => ({
	name: "changes",
	params: { ...repoParams(org.value, repo.value) },
	query: { ref: refName.value, ...(here.value ? { path: here.value } : {}) },
}));
const searchLink = computed(() => ({ name: "code-search", params: { ...repoParams(org.value, repo.value) }, query: { ref: refName.value } }));
const commitLink = (sha: string) => ({ name: "change", params: { ...repoParams(org.value, repo.value), sha } });

const cardStyles = card();
const styles = {
	layout: css({
		display: "grid",
		gridTemplateColumns: { base: "1fr", lg: "280px minmax(0, 1fr)" },
		gap: "5",
		alignItems: "start",
	}),
	side: css({
		position: { lg: "sticky" },
		top: "4",
		h: { base: "72", lg: "calc(100vh - 12rem)" },
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
		display: { base: "none", lg: "block" },
	}),
	main: css({ display: "grid", gap: "4", minW: 0 }),
	bar: css({ display: "flex", alignItems: "center", gap: "3", flexWrap: "wrap" }),
	crumbs: css({
		display: "flex",
		alignItems: "center",
		gap: "1",
		fontFamily: "mono",
		fontSize: "md",
		flexWrap: "wrap",
		minW: 0,
		"& a": { color: "accent.fg", _hover: { textDecoration: "underline" } },
	}),
	sep: css({ color: "fg.subtle" }),
	spacer: css({ flex: 1 }),
	commit: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		px: "4",
		py: "2.5",
		fontSize: "md",
		bg: "bg.subtle",
		borderBottomWidth: "1px",
		borderColor: "border.default",
		minW: 0,
	}),
	subject: css({ flex: 1, minW: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", "& a:hover": { textDecoration: "underline" } }),
	when: css({ color: "fg.muted", fontSize: "sm", whiteSpace: "nowrap" }),
	table: css({ w: "full", fontSize: "md", borderCollapse: "collapse" }),
	row: css({
		"& td": { px: "4", py: "1.5", borderTopWidth: "1px", borderColor: "border.default" },
		_hover: { bg: "bg.subtle" },
	}),
	entry: css({ display: "flex", alignItems: "center", gap: "2", "& a:hover": { textDecoration: "underline", color: "accent.fg" } }),
	dirIcon: css({ color: "accent.fg" }),
	fileIcon: css({ color: "fg.subtle" }),
	size: css({ color: "fg.muted", textAlign: "right", fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" }),
	fileHead: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		px: "4",
		h: "11",
		bg: "bg.subtle",
		borderBottomWidth: "1px",
		borderColor: "border.default",
		fontSize: "md",
	}),
	name: css({ fontFamily: "mono", fontWeight: "semibold" }),
	notice: css({ px: "4", py: "6", color: "fg.muted", textAlign: "center" }),
	readme: css({ px: "6", py: "5" }),
	readmeHead: css({ display: "flex", alignItems: "center", gap: "2", px: "4", h: "10", borderBottomWidth: "1px", borderColor: "border.default", fontWeight: "semibold", fontSize: "md" }),
	segmented: css({ display: "inline-flex", borderWidth: "1px", borderColor: "border.default", borderRadius: "md", overflow: "hidden", "& button": { px: "2.5", h: "7", fontSize: "sm" }, "& button[aria-pressed=true]": { bg: "bg.muted", fontWeight: "medium" } }),
};
</script>

<template>
	<EmptyState
		v-if="empty"
		icon="code"
		title="Nothing pushed yet"
		description="This repository has no commits. Push a branch and its files appear here."
	/>
	<ProblemAlert v-else-if="page.error.value" :error="page.error.value" @retry="page.reload()" />
	<Skeleton v-else-if="!page.data.value" :rows="8" />
	<div v-else :class="styles.layout">
		<aside :class="styles.side">
			<CodeTree
				:key="treeKey"
				:paths="treePathsState"
				:expanded="page.data.value.expanded"
				:selected="selected"
				:load="loadDir"
				label="Files"
				@select="open"
			/>
		</aside>
		<div :class="styles.main">
			<div :class="styles.bar">
				<RefPicker :org="org" :repo="repo" :current="refName" :kind="page.data.value.at.kind" @select="switchRef" />
				<nav :class="styles.crumbs" aria-label="Path">
					<RouterLink :to="link('tree', '')">{{ repo }}</RouterLink>
					<template v-for="(crumb, index) in crumbs(here)" :key="crumb.path">
						<span :class="styles.sep">/</span>
						<RouterLink v-if="index < crumbs(here).length - 1" :to="link('tree', crumb.path)">{{ crumb.name }}</RouterLink>
						<span v-else>{{ crumb.name }}</span>
					</template>
				</nav>
				<span :class="styles.spacer" />
				<RouterLink :to="searchLink" :class="button({ variant: 'ghost', size: 'sm' })">
					<Icon name="search" :size="14" /> Search
				</RouterLink>
				<RouterLink :to="historyLink" :class="button({ variant: 'ghost', size: 'sm' })">
					<Icon name="history" :size="14" /> History
				</RouterLink>
			</div>

			<section v-if="page.data.value.listing" :class="cardStyles.root" aria-label="Directory">
				<div v-if="page.data.value.listing.commit" :class="styles.commit">
					<Id
						v-if="page.data.value.listing.commit.change_id"
						:value="page.data.value.listing.commit.change_id"
						:display="shortChange(page.data.value.listing.commit.change_id)"
						muted
					/>
					<span :class="styles.subject">
						<RouterLink :to="commitLink(page.data.value.listing.commit.sha)">{{ page.data.value.listing.commit.subject }}</RouterLink>
						· {{ page.data.value.listing.commit.author }}
					</span>
					<Id :value="page.data.value.listing.commit.sha" :chars="8" muted />
					<span :class="styles.when">{{ relativeTime(Date.parse(page.data.value.listing.commit.commit_date)) }}</span>
				</div>
				<table :class="styles.table">
					<tbody>
						<tr v-if="here" :class="styles.row">
							<td colspan="2">
								<span :class="styles.entry">
									<Icon name="folder" :size="15" :class="styles.dirIcon" />
									<RouterLink :to="link('tree', parentOf(here))">..</RouterLink>
								</span>
							</td>
						</tr>
						<tr v-for="entry in page.data.value.listing.entries" :key="entry.name" :class="styles.row">
							<td>
								<span :class="styles.entry">
									<Icon
										:name="entry.type === 'tree' ? 'folder' : 'file'"
										:size="15"
										:class="entry.type === 'tree' ? styles.dirIcon : styles.fileIcon"
									/>
									<span v-if="entry.type === 'commit'">{{ entry.name }} @ <Id :value="entry.sha" :chars="8" muted /></span>
									<RouterLink v-else :to="link(entry.type === 'tree' ? 'tree' : 'blob', here ? `${here}/${entry.name}` : entry.name)">
										{{ entry.name }}
									</RouterLink>
								</span>
							</td>
							<td :class="styles.size">{{ entry.size >= 0 ? formatBytes(entry.size) : "" }}</td>
						</tr>
					</tbody>
				</table>
				<p v-if="page.data.value.listing.entries.length === 0" :class="styles.notice">This directory is empty.</p>
			</section>

			<section v-if="page.data.value.listing?.readme" :class="cardStyles.root" aria-label="README">
				<div :class="styles.readmeHead"><Icon name="file" :size="15" /> {{ page.data.value.listing.readme.name }}</div>
				<div :class="styles.readme"><MarkdownView :source="page.data.value.listing.readme.contents" /></div>
			</section>

			<ExtSlot v-if="page.data.value.blob" :org="org" :repo="repo" slot="file.decorator" :view="fileView" />
			<section v-if="page.data.value.blob" :class="cardStyles.root" :aria-label="page.data.value.blob.name">
				<div :class="styles.fileHead">
					<Icon name="file" :size="15" />
					<span :class="styles.name">{{ page.data.value.blob.name }}</span>
					<span :class="styles.when">{{ formatBytes(page.data.value.blob.size) }}</span>
					<span :class="styles.spacer" />
					<div v-if="viewers.length > 1 && page.data.value.blob.contents !== undefined" :class="styles.segmented" role="group" aria-label="View">
						<button
							v-for="option in viewers"
							:key="option.key"
							type="button"
							:aria-pressed="viewer.key === option.key"
							@click="chosen = option.key"
						>
							{{ option.label }}
						</button>
					</div>
					<a v-if="page.data.value.blob.contents !== undefined" :href="rawUrl" :class="button({ variant: 'ghost', size: 'sm' })" target="_blank" rel="noopener">Raw</a>
				</div>
				<p v-if="page.data.value.blob.binary" :class="styles.notice">This is a binary file ({{ formatBytes(page.data.value.blob.size) }}).</p>
				<p v-else-if="page.data.value.blob.too_large" :class="styles.notice">
					This file is too large to show ({{ formatBytes(page.data.value.blob.size) }}).
				</p>
				<div v-else-if="viewer.contribution" :class="styles.readme" data-testid="file-renderer">
					<ExtView :org="org" :repo="repo" :contribution="viewer.contribution" :view="fileView" />
				</div>
				<div v-else-if="viewer.key === 'preview'" :class="styles.readme">
					<MarkdownView :source="page.data.value.blob.contents ?? ''" />
				</div>
				<CodeFile
					v-else
					:name="page.data.value.blob.path"
					:contents="page.data.value.blob.contents ?? ''"
					:line="selectedLine"
					@line="selectLine"
				/>
			</section>
		</div>
	</div>
</template>
