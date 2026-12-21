<script setup lang="ts">
/**
 * One node of the sidebar tree; a group lists its children when expanded, and a repository its
 * cuenv projects or its tabs (see `TreeRepoRows`).
 */
import { computed } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { nodeLocation } from "../lib/paths.ts";
import { treeNav } from "../lib/tree-nav.ts";
import type { TreeChild } from "../lib/types.ts";
import Icon from "./ui/Icon.vue";
import Avatar from "./ds/Avatar.vue";
import TreeRepoRows from "./tree/TreeRepoRows.vue";

defineOptions({ name: "TreeNavItem" });
const props = defineProps<{ node: TreeChild; active: string; depth: number }>();

const group = computed(() => props.node.kind === "group");
const expanded = computed(() => treeNav.isExpanded(props.node.path));
const listing = computed(() => (group.value && expanded.value ? treeNav.listing(props.node.path) : undefined));
/** The page shows this node, or something under it. */
const route = useRoute();
const current = computed(() => props.active === props.node.path && typeof route.params.project !== "string");
const within = computed(() => props.active.startsWith(`${props.node.path}/`));

const styles = {
	row: css({ display: "flex", alignItems: "center", gap: "1", minH: "8", borderRadius: "md", _hover: { bg: "bg.hover" } }),
	toggle: css({
		display: "inline-grid",
		placeItems: "center",
		w: "5",
		h: "5",
		flexShrink: 0,
		color: "fg.muted",
		borderRadius: "sm",
		cursor: "pointer",
		focusRing: "outside",
	}),
	link: css({
		display: "flex",
		alignItems: "center",
		gap: "1.5",
		flex: 1,
		minW: 0,
		py: "1",
		pr: "2",
		color: "fg.default",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		borderRadius: "sm",
		focusRing: "outside",
	}),
	current: css({ bg: "bg.active", fontWeight: "medium", "& a": { color: "fg.default" }, "& svg": { color: "accent.fg" } }),
	within: css({ fontWeight: "medium" }),
	icon: css({ color: "fg.subtle", flexShrink: 0 }),
	name: css({ flex: 1, minW: 0, overflow: "hidden", textOverflow: "ellipsis" }),
	children: css({ display: "grid", gap: "0.5" }),
	muted: css({ color: "fg.muted", fontSize: "xs", py: "1" }),
};
</script>

<template>
	<li role="treeitem" :aria-expanded="expanded" :aria-current="current ? 'page' : undefined">
		<div :class="[styles.row, current && styles.current]" :style="{ paddingLeft: `${props.depth * 12}px` }">
			<button
				type="button"
				:class="styles.toggle"
				:aria-label="`${expanded ? 'Collapse' : 'Expand'} ${props.node.path}`"
				:data-testid="`tree-toggle-${props.node.path}`"
				@click="treeNav.toggle(props.node.path)"
			>
				<Icon :name="expanded ? 'chevron-down' : 'chevron-right'" :size="14" />
			</button>
			<RouterLink
				:to="nodeLocation(props.node.path)"
				:class="[styles.link, within && styles.within]"
				:title="props.node.path"
				:data-testid="`tree-link-${props.node.path}`"
			>
				<Avatar v-if="props.node.image" :name="props.node.slug" :src="props.node.image" shape="square" size="xs" />
				<Icon v-else :name="group ? 'org' : 'repo'" :size="14" :class="styles.icon" />
				<span :class="styles.name">{{ props.node.slug }}</span>
			</RouterLink>
		</div>
		<TreeRepoRows v-if="!group && expanded" :repo-path="props.node.path" :depth="props.depth + 1" />
		<ul v-if="expanded && listing" :class="styles.children" role="group">
			<li v-if="listing.loading && !listing.children" :class="styles.muted" :style="{ paddingLeft: `${(props.depth + 1) * 12 + 20}px` }">Loading…</li>
			<li v-else-if="listing.error" :class="styles.muted" :style="{ paddingLeft: `${(props.depth + 1) * 12 + 20}px` }">Could not list.</li>
			<li v-else-if="listing.children?.length === 0" :class="styles.muted" :style="{ paddingLeft: `${(props.depth + 1) * 12 + 20}px` }">Empty</li>
			<TreeNavItem
				v-for="child in listing.children ?? []"
				:key="child.path"
				:node="child"
				:active="props.active"
				:depth="props.depth + 1"
			/>
		</ul>
	</li>
</template>
