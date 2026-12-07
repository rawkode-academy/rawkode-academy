<script setup lang="ts">
/**
 * The sidebar: the forge's tree of groups and repositories, expanded lazily, with the page's
 * node highlighted and its ancestors open, and a jump field that goes to any path (offering
 * every node's path as it is typed).
 */
import { computed, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { field } from "styled-system/recipes";
import { client } from "../lib/client.ts";
import { joinPath, nodeLocation, orgParam } from "../lib/paths.ts";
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
watch(
	() => settings.sandbox,
	() => {
		treeNav.reset();
		paths.value = null;
	},
);

const top = computed(() => treeNav.listing(""));

// The jump field: every node's path, listed once it is first focused.
const jump = ref("");
const paths = ref<string[] | null>(null);
const loadPaths = async () => {
	if (paths.value) return;
	try {
		paths.value = (await client.allNodes()).map((n) => n.path);
	} catch {
		paths.value = [];
	}
};
const go = async () => {
	const path = jump.value.trim().replace(/^\/+|\/+$/g, "");
	if (!path) return;
	jump.value = "";
	await router.push(nodeLocation(path));
};

const styles = {
	root: css({ display: "grid", gap: "3", alignContent: "start" }),
	tree: css({ display: "grid", gap: "0.5", fontSize: "sm" }),
	heading: css({ fontSize: "xs", fontWeight: "semibold", color: "fg.muted", textTransform: "uppercase", letterSpacing: "0.04em", px: "2" }),
	muted: css({ color: "fg.muted", fontSize: "sm", px: "2" }),
};
</script>

<template>
	<nav :class="styles.root" aria-label="Groups and repositories" data-testid="tree-nav">
		<form role="search" @submit.prevent="go">
			<input
				v-model="jump"
				:class="field()"
				type="search"
				list="tree-nav-paths"
				placeholder="Jump to a path"
				aria-label="Jump to a group or repository by its path"
				data-testid="tree-jump"
				@focus="loadPaths"
			/>
			<datalist id="tree-nav-paths">
				<option v-for="path in paths ?? []" :key="path" :value="path" />
			</datalist>
		</form>
		<h2 :class="styles.heading">Tree</h2>
		<p v-if="top.loading && !top.children" :class="styles.muted">Loading…</p>
		<p v-else-if="top.error" :class="styles.muted">The tree could not be listed.</p>
		<p v-else-if="top.children?.length === 0" :class="styles.muted">Nothing yet.</p>
		<ul v-else :class="styles.tree" role="tree">
			<TreeNavItem v-for="child in top.children" :key="child.path" :node="child" :active="active" :depth="0" />
		</ul>
	</nav>
</template>
