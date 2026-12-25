<script setup lang="ts">
/**
 * The dialog lists the forge's tree of groups and repositories, expanded lazily, with the page's
 * node highlighted and its ancestors open, top-level repositories above groups, and a jump field
 * that goes to any path, listing the paths and abbreviations (`a/p` for `acme/platform`) that
 * match as it is typed.
 */
import { computed, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { field } from "styled-system/recipes";
import { client } from "../lib/client.ts";
import { joinPath, jumpMatches, nodeLocation, orgParam } from "../lib/paths.ts";
import { settings } from "../lib/settings.ts";
import { treeNav } from "../lib/tree-nav.ts";
import TreeNavItem from "./TreeNavItem.vue";

const route = useRoute();
const router = useRouter();

/** The node the page shows: a group or repository path, or "" off the tree. */
const active = computed(() => {
	if (route.name === "node") return ([] as string[]).concat(route.params.path ?? []).join("/");
	if (typeof route.params.repo === "string") return joinPath(orgParam(route.params), route.params.repo);
	return "";
});
watch(active, (path) => path && treeNav.reveal(path), { immediate: true });
// A monorepo opens on its projects, which the tree lists in place of a page of its own, and a
// project's page opens its repository. The repository's page lists its projects for the tree.
const pageRepo = computed(() => {
	if (typeof route.params.repo === "string") return active.value;
	if (route.name !== "node" || !active.value) return "";
	// A node's page is a repository's when its parent lists it as one.
	const parent = active.value.split("/").slice(0, -1).join("/");
	const listed = treeNav.listing(parent).children?.find((child) => child.path === active.value);
	return listed?.kind === "repo" ? active.value : "";
});
watch(
	() => {
		if (!pageRepo.value) return null;
		const listed = treeNav.knownProjects(pageRepo.value);
		return typeof route.params.project === "string" || (listed?.length ?? 0) >= 2 ? pageRepo.value : null;
	},
	(repo) => repo && treeNav.open(repo),
	{ immediate: true },
);
watch(
	() => settings.sandbox,
	() => {
		paths.value = null;
	},
);

const top = computed(() => treeNav.listing(""));
const topRepos = computed(() => (top.value.children ?? []).filter((child) => child.kind === "repo"));
const topGroups = computed(() => (top.value.children ?? []).filter((child) => child.kind === "group"));

// The jump field: every node's path, listed once it is first focused.
const jump = ref("");
const paths = ref<string[] | null>(null);
const loadPaths = async () => {
	if (paths.value || !jump.value.trim()) return;
	const sandbox = settings.sandbox;
	paths.value = [];
	try {
		const known = (await client.allNodes()).map((n) => n.path);
		if (settings.sandbox === sandbox) paths.value = known;
	} catch {
		if (settings.sandbox === sandbox) paths.value = null;
	}
};
const matches = computed(() => jumpMatches(jump.value, paths.value ?? []));
const open = async (path: string) => {
	jump.value = "";
	await router.push(nodeLocation(path));
};
/** Enter opens the typed path if it is one, else the best match, else the typed path (which
 * then says it is missing). */
const go = async () => {
	const typed = jump.value.trim().replace(/^\/+|\/+$/g, "");
	if (!typed) return;
	const known = paths.value?.includes(typed);
	await open(known ? typed : matches.value[0] ?? typed);
};

const styles = {
	root: css({ display: "grid", gap: "3", alignContent: "start" }),
	tree: css({ display: "grid", gap: "px", fontSize: "md" }),
	heading: css({
		display: "flex",
		justifyContent: "space-between",
		alignItems: "center",
		fontSize: "xs",
		fontWeight: "semibold",
		color: "fg.subtle",
		textTransform: "uppercase",
		letterSpacing: "0.06em",
		px: "2",
		pt: "1",
	}),
	divider: css({
		my: "2",
		mx: "2",
		borderTopWidth: "1px",
		borderColor: "border.default",
	}),
	matches: css({
		display: "grid",
		gap: "0.5",
		mt: "1",
		p: "1",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		bg: "bg.default",
		fontSize: "sm",
	}),
	match: css({
		display: "block",
		w: "full",
		textAlign: "left",
		px: "2",
		py: "1",
		borderRadius: "sm",
		cursor: "pointer",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		_hover: { bg: "bg.subtle" },
		focusRing: "outside",
	}),
	muted: css({ color: "fg.muted", fontSize: "sm", px: "2" }),
	jump: css({ bg: "bg.surface", pl: "8", backgroundImage: "url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='14' height='14' viewBox='0 0 24 24' fill='none' stroke='%23948A7F' stroke-width='2' stroke-linecap='round'%3E%3Cpath d='M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14z'/%3E%3Cpath d='M20 20l-4-4'/%3E%3C/svg%3E\")", backgroundRepeat: "no-repeat", backgroundPosition: "0.65rem center" }),
};
</script>

<template>
	<nav :class="styles.root" aria-label="Groups and repositories" data-testid="tree-nav">
		<form role="search" @submit.prevent="go">
			<input
				v-model="jump"
				:class="[field({ size: 'sm' }), styles.jump]"
				type="search"
				placeholder="Jump to…"
				aria-label="Jump to a group or repository by its path or an abbreviation of it"
				aria-controls="tree-nav-matches"
				autocomplete="off"
				data-testid="tree-jump"
				@input="loadPaths"
			/>
			<ul v-if="matches.length > 0" id="tree-nav-matches" :class="styles.matches" role="listbox" aria-label="Matching paths">
				<li v-for="path in matches" :key="path" role="option" :aria-selected="false">
					<button type="button" :class="styles.match" :data-testid="`tree-match-${path}`" @click="open(path)">
						{{ path }}
					</button>
				</li>
			</ul>
		</form>
		<h2 :class="styles.heading">Tree</h2>
		<p v-if="top.loading && !top.children" :class="styles.muted">Loading…</p>
		<p v-else-if="top.error" :class="styles.muted">The tree could not be listed.</p>
		<p v-else-if="top.children?.length === 0" :class="styles.muted">Nothing yet.</p>
		<ul v-else :class="styles.tree" role="tree">
			<TreeNavItem v-for="child in topRepos" :key="child.path" :node="child" :active="active" :depth="0" />
			<li
				v-if="topRepos.length > 0 && topGroups.length > 0"
				role="separator"
				:class="styles.divider"
				data-testid="tree-divider"
			/>
			<TreeNavItem v-for="child in topGroups" :key="child.path" :node="child" :active="active" :depth="0" />
		</ul>
	</nav>
</template>
