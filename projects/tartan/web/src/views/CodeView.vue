<script setup lang="ts">
/**
 * A repository's files at a ref: `-/tree/<ref>/<path>` lists a directory, `-/blob/<ref>/<path>`
 * shows a file. The address is resolved by the forge (a branch name may hold slashes), then
 * every read names the commit it resolved to. Pierre's file tree sits beside the page and
 * loads directories as they open.
 */
import { computed, defineAsyncComponent, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { card, segmented } from "styled-system/recipes";
import { Avatar, Button } from "../components/ds/index.ts";
import DocumentView from "../components/code/DocumentView.vue";
import RefPicker from "../components/code/RefPicker.vue";
import ExtSlot from "../components/ext/ExtSlot.vue";
import ExtView from "../components/ext/ExtView.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { useWide } from "../lib/layout.ts";
import { isNotFound } from "../lib/api.ts";
import { settings } from "../lib/settings.ts";
import { client } from "../lib/client.ts";
import { codeRest, directoryAt, resolveRead } from "../lib/page-reads.ts";
import {
	crumbs,
	formatBytes,
	isAsciidoc,
	isMarkdown,
	parentOf,
	readmeOf,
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
import { absoluteTime, relativeTime } from "../lib/time.ts";
import { repoParams } from "../lib/paths.ts";

const wide = useWide();
const CodeFile = defineAsyncComponent({
	loader: () => import("../components/code/CodeFile.vue"),
	loadingComponent: Skeleton,
});
const CodeTree = defineAsyncComponent(() => import("../components/code/CodeTree.vue"));

const { org, repo, contributions } = useRepo();
const RENDERER = "file.renderer:";
const route = useRoute();
const router = useRouter();

const mode = computed<"tree" | "blob">(() => (route.name === "code-blob" ? "blob" : "tree"));
const rest = computed(() => codeRest(route.params.rest));
const selectedLine = computed(() => {
	const line = Number(route.query.L);
	return Number.isInteger(line) && line > 0 ? line : null;
});

interface Page {
	at: Resolved;
	listing?: TreeListing;
	blob?: Blob;
}

const resolved = useResource(async (signal) => {
	try {
		return await resolveRead.take(signal, org.value, repo.value, rest.value);
	} catch (error) {
		// Only a missing ref can mean the repository is empty.
		if (isNotFound(error) && !signal.aborted) {
			const refs = await client.code.refs(org.value, repo.value, signal);
			if (!refs.head) return null;
		}
		throw error;
	}
}, [org, repo, rest, mode, () => settings.sandbox]);

// Only keep the directories on the current path, at this exact commit. Browsing
// sibling files can reuse their parents without caching mutable branch resolutions.
const directories = new Map<string, TreeListing>();
watch([org, repo, () => settings.sandbox], () => directories.clear(), { flush: "sync" });
const directory = async (at: Resolved, path: string, signal: AbortSignal) => {
	const known = directories.get(path);
	if (known?.sha === at.sha) return known;
	const listing = await directoryAt(org.value, repo.value, at.sha, path, signal);
	if (!signal.aborted) directories.set(path, listing);
	return listing;
};
const dirs = computed(() => {
	const at = resolved.data.value;
	if (!at) return [];
	const path = mode.value === "blob" ? parentOf(at.path) : at.path;
	return ["", ...crumbs(path).map((crumb) => crumb.path)];
});

const page = useResource<Page | undefined>(async (signal) => {
	const at = resolved.data.value;
	if (!at) return;
	for (const path of directories.keys()) if (!dirs.value.includes(path)) directories.delete(path);
	if (mode.value === "blob") {
		try {
			return { at, blob: await client.code.blob(org.value, repo.value, at.sha, at.path, signal) };
		} catch (error) {
			// A link in a document does not say whether it names a file or a directory.
			if (!isNotFound(error) || signal.aborted) throw error;
			await directory(at, at.path, signal).catch(() => {
				throw error;
			});
			if (!signal.aborted) void router.replace({ name: "code-tree", params: route.params, hash: route.hash });
			return;
		}
	}
	return { at, listing: await directory(at, at.path, signal) };
}, [resolved.data]);

// A slow parent directory must not hold up the file or directory the user requested.
const parents = useResource(async (signal) => {
	const at = resolved.data.value;
	if (!at || !wide.value) return [];
	const paths = mode.value === "blob" ? dirs.value : dirs.value.slice(0, -1);
	return (await Promise.all(paths.map(async (path) => {
		const listing = await directory(at, path, signal);
		return treePaths(path, listing.entries);
	}))).flat();
}, [resolved.data, wide]);
const treePathsState = computed(() => {
	const current = page.data.value;
	const paths = parents.data.value ?? [];
	return current?.listing ? paths.concat(treePaths(current.at.path, current.listing.entries)) : paths;
});
const expanded = computed(() => dirs.value.slice(1).map((dir) => `${dir}/`));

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

const isDocument = computed(() => {
	const name = page.data.value?.blob?.name ?? "";
	return isMarkdown(name) || isAsciidoc(name);
});
const readme = computed(() => (page.data.value?.listing ? readmeOf(page.data.value.listing) : undefined));

/** Extensions' renderers for this file: `file.renderer:<glob>` contributions whose glob matches. */
const renderers = computed(() => {
	const blob = page.data.value?.blob;
	if (!blob || blob.contents === undefined) return [];
	return (contributions.value?.contributions ?? []).filter(
		(c) => c.slot.startsWith(RENDERER) && globMatches(c.slot.slice(RENDERER.length), blob.path),
	);
});
/** The ways to view the file: each renderer, a document's preview, and the source. */
const viewers = computed(() => [
	...renderers.value.map((c) => ({ key: `${c.extension}/${c.id}`, label: c.title ?? c.extensionName, contribution: c })),
	...(isDocument.value ? [{ key: "preview", label: "Preview", contribution: undefined }] : []),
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
const segmentedStyles = segmented();
const styles = {
	layout: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "260px minmax(0, 1fr)", xl: "288px minmax(0, 1fr)" },
		gap: "6",
		alignItems: "start",
	}),
	side: css({
		position: { lg: "sticky" },
		top: "4",
		h: { lg: "calc(100dvh - 14rem)" },
		minH: "80",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		overflow: "hidden",
		display: { base: "none", lg: "block" },
	}),
	main: css({ display: "grid", gap: "4", minW: 0 }),
	bar: css({ display: "flex", alignItems: "center", gap: "3", flexWrap: "wrap", minH: "8" }),
	crumbs: css({
		display: "flex",
		alignItems: "center",
		gap: "1",
		fontFamily: "mono",
		fontSize: "md",
		flexWrap: "wrap",
		minW: 0,
		color: "fg.default",
		"& a": { color: "fg.muted", _hover: { color: "accent.fg", textDecoration: "underline" } },
	}),
	current: css({ fontWeight: "semibold" }),
	sep: css({ color: "fg.subtle" }),
	tools: css({ display: "flex", alignItems: "center", gap: "1", ml: "auto" }),
	spacer: css({ flex: 1 }),
	commit: css({
		display: "flex",
		alignItems: "center",
		gap: "2.5",
		px: { base: "4", sm: "5" },
		minH: "12",
		py: "2",
		fontSize: "md",
		borderBottomWidth: "1px",
		borderColor: "border.default",
		minW: 0,
	}),
	author: css({ fontWeight: "medium", flexShrink: 0 }),
	subject: css({
		flex: 1,
		minW: 0,
		color: "fg.muted",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		"& a": { _hover: { color: "accent.fg", textDecoration: "underline" } },
	}),
	commitSha: css({ fontSize: "sm", display: { base: "none", sm: "inline" } }),
	when: css({ color: "fg.subtle", fontSize: "sm", whiteSpace: "nowrap" }),
	entries: css({ display: "grid" }),
	row: css({
		position: "relative",
		display: "flex",
		alignItems: "center",
		gap: "2.5",
		px: { base: "4", sm: "5" },
		h: "10",
		fontSize: "md",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		_hover: { bg: "bg.hover" },
	}),
	entryLink: css({
		minW: 0,
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		color: "fg.default",
		_after: { content: '""', position: "absolute", inset: "0" },
		_hover: { color: "accent.fg" },
		_focusVisible: { outline: "none", _after: { outline: "2px solid token(colors.accent.solid)", outlineOffset: "-2px" } },
	}),
	dirIcon: css({ color: "accent.fg", flexShrink: 0 }),
	fileIcon: css({ color: "fg.subtle", flexShrink: 0 }),
	size: css({ ml: "auto", pl: "4", color: "fg.subtle", fontSize: "sm", fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" }),
	fileHead: css({ flexWrap: "wrap", rowGap: "2" }),
	name: css({ fontFamily: "mono", fontWeight: "semibold", fontSize: "md", minW: 0, overflowWrap: "anywhere" }),
	fileTools: css({ display: "flex", alignItems: "center", gap: "2", ml: "auto" }),
	notice: css({ px: "5", py: "10", color: "fg.muted", textAlign: "center", fontSize: "md" }),
	readme: css({ px: { base: "4", sm: "8" }, py: { base: "5", sm: "6" } }),
	headTitle: css({ "& svg": { color: "fg.muted" } }),
};
</script>

<template>
	<EmptyState
		v-if="resolved.data.value === null"
		icon="code"
		title="Nothing pushed yet"
		description="This repository has no commits. Push a branch and its files appear here."
	/>
	<ProblemAlert v-else-if="resolved.error.value" :error="resolved.error.value" @retry="resolved.reload()" />
	<ProblemAlert v-else-if="page.error.value" :error="page.error.value" @retry="page.reload()" />
	<Skeleton v-else-if="!page.data.value" :rows="8" />
	<div v-else :class="styles.layout">
		<aside v-if="wide" :class="styles.side">
			<ProblemAlert v-if="parents.error.value" :error="parents.error.value" @retry="parents.reload()" />
			<Skeleton v-else-if="!parents.data.value" :rows="5" />
			<CodeTree
				v-else
				:key="page.data.value.at.sha"
				:paths="treePathsState"
				:expanded="expanded"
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
					<RouterLink v-if="here" :to="link('tree', '')">{{ repo }}</RouterLink>
					<span v-else :class="styles.current">{{ repo }}</span>
					<template v-for="(crumb, index) in crumbs(here)" :key="crumb.path">
						<span :class="styles.sep">/</span>
						<RouterLink v-if="index < crumbs(here).length - 1" :to="link('tree', crumb.path)">{{ crumb.name }}</RouterLink>
						<span v-else :class="styles.current">{{ crumb.name }}</span>
					</template>
				</nav>
				<div :class="styles.tools">
					<Button :to="searchLink" variant="ghost" size="sm" icon="search">Search</Button>
					<Button :to="historyLink" variant="ghost" size="sm" icon="history">History</Button>
				</div>
			</div>

			<section v-if="page.data.value.listing" :class="cardStyles.root" aria-label="Directory">
				<div v-if="page.data.value.listing.commit" :class="styles.commit">
					<Avatar :name="page.data.value.listing.commit.author" size="sm" />
					<span :class="styles.author">{{ page.data.value.listing.commit.author }}</span>
					<span :class="styles.subject">
						<RouterLink :to="commitLink(page.data.value.listing.commit.sha)">{{ page.data.value.listing.commit.subject }}</RouterLink>
					</span>
					<Id
						v-if="page.data.value.listing.commit.change_id"
						:class="styles.commitSha"
						:value="page.data.value.listing.commit.change_id"
						:display="shortChange(page.data.value.listing.commit.change_id)"
						muted
					/>
					<Id :class="styles.commitSha" :value="page.data.value.listing.commit.sha" :chars="7" bare muted />
					<span :class="styles.when" :title="absoluteTime(Date.parse(page.data.value.listing.commit.commit_date))">
						{{ relativeTime(Date.parse(page.data.value.listing.commit.commit_date)) }}
					</span>
				</div>
				<div :class="styles.entries" role="list">
					<div v-if="here" :class="styles.row" role="listitem">
						<Icon name="folder" :size="15" :class="styles.dirIcon" />
						<RouterLink :to="link('tree', parentOf(here))" :class="styles.entryLink" aria-label="Parent directory">..</RouterLink>
					</div>
					<div v-for="entry in page.data.value.listing.entries" :key="entry.name" :class="styles.row" role="listitem">
						<Icon
							:name="entry.type === 'tree' ? 'folder' : 'file'"
							:size="15"
							:class="entry.type === 'tree' ? styles.dirIcon : styles.fileIcon"
						/>
						<span v-if="entry.type === 'commit'">{{ entry.name }} @ <Id :value="entry.sha" :chars="7" bare muted /></span>
						<RouterLink
							v-else
							:class="styles.entryLink"
							:to="link(entry.type === 'tree' ? 'tree' : 'blob', here ? `${here}/${entry.name}` : entry.name)"
						>
							{{ entry.name }}
						</RouterLink>
						<span :class="styles.size">{{ entry.size >= 0 ? formatBytes(entry.size) : "" }}</span>
					</div>
				</div>
				<p v-if="page.data.value.listing.entries.length === 0" :class="styles.notice">This directory is empty.</p>
			</section>

			<section v-if="readme" :class="cardStyles.root" aria-label="README">
				<div :class="cardStyles.header">
					<h2 :class="[cardStyles.title, styles.headTitle]"><Icon name="file" :size="15" /> {{ readme.name }}</h2>
				</div>
				<div :class="styles.readme">
					<DocumentView
						:org="org"
						:repo="repo"
						:at="page.data.value.at"
						:path="here ? `${here}/${readme.name}` : readme.name"
						:source="readme.contents"
					/>
				</div>
			</section>

			<ExtSlot v-if="page.data.value.blob" :org="org" :repo="repo" slot="file.decorator" :view="fileView" />
			<section v-if="page.data.value.blob" :class="cardStyles.root" :aria-label="page.data.value.blob.name">
				<div :class="[cardStyles.header, styles.fileHead]">
					<h2 :class="[cardStyles.title, styles.headTitle]">
						<Icon name="file" :size="15" />
						<span :class="styles.name">{{ page.data.value.blob.name }}</span>
						<span :class="styles.when">{{ formatBytes(page.data.value.blob.size) }}</span>
					</h2>
					<div :class="styles.fileTools">
						<div
							v-if="viewers.length > 1 && page.data.value.blob.contents !== undefined"
							:class="segmentedStyles.root"
							role="group"
							aria-label="View"
						>
							<button
								v-for="option in viewers"
								:key="option.key"
								type="button"
								:class="segmentedStyles.item"
								:aria-pressed="viewer.key === option.key"
								@click="chosen = option.key"
							>
								{{ option.label }}
							</button>
						</div>
						<Button
							v-if="page.data.value.blob.contents !== undefined"
							:href="rawUrl"
							variant="ghost"
							size="sm"
							icon="external"
							target="_blank"
							rel="noopener"
						>Raw</Button>
					</div>
				</div>
				<p v-if="page.data.value.blob.binary" :class="styles.notice">This is a binary file ({{ formatBytes(page.data.value.blob.size) }}).</p>
				<p v-else-if="page.data.value.blob.too_large" :class="styles.notice">
					This file is too large to show ({{ formatBytes(page.data.value.blob.size) }}).
				</p>
				<div v-else-if="viewer.contribution" :class="styles.readme" data-testid="file-renderer">
					<ExtView :org="org" :repo="repo" :contribution="viewer.contribution" :view="fileView" />
				</div>
				<div v-else-if="viewer.key === 'preview'" :class="styles.readme">
					<DocumentView
						:org="org"
						:repo="repo"
						:at="page.data.value.at"
						:path="page.data.value.blob.path"
						:source="page.data.value.blob.contents ?? ''"
					/>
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
