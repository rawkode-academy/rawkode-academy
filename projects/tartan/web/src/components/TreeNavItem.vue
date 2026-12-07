<script setup lang="ts">
/** One node of the sidebar tree; a group lists its children when expanded. */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { nodeLocation } from "../lib/paths.ts";
import { treeNav } from "../lib/tree-nav.ts";
import type { TreeChild } from "../lib/types.ts";
import Icon from "./ui/Icon.vue";

defineOptions({ name: "TreeNavItem" });
const props = defineProps<{ node: TreeChild; active: string; depth: number }>();

const group = computed(() => props.node.kind === "group");
const expanded = computed(() => group.value && treeNav.isExpanded(props.node.path));
const listing = computed(() => (expanded.value ? treeNav.listing(props.node.path) : undefined));
/** The page shows this node, or something under it. */
const current = computed(() => props.active === props.node.path);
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
	spacer: css({ w: "5", flexShrink: 0 }),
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
	count: css({
		flexShrink: 0,
		px: "1.5",
		borderRadius: "full",
		fontSize: "xs",
		fontVariantNumeric: "tabular-nums",
		color: "fg.subtle",
	}),
	none: css({ bg: "transparent", color: "fg.subtle" }),
	children: css({ display: "grid", gap: "0.5" }),
	muted: css({ color: "fg.muted", fontSize: "xs", py: "1" }),
};
</script>

<template>
	<li role="treeitem" :aria-expanded="group ? expanded : undefined" :aria-current="current ? 'page' : undefined">
		<div :class="[styles.row, current && styles.current]" :style="{ paddingLeft: `${props.depth * 12}px` }">
			<button
				v-if="group"
				type="button"
				:class="styles.toggle"
				:aria-label="`${expanded ? 'Collapse' : 'Expand'} ${props.node.path}`"
				:data-testid="`tree-toggle-${props.node.path}`"
				@click="treeNav.toggle(props.node.path)"
			>
				<Icon :name="expanded ? 'chevron-down' : 'chevron-right'" :size="14" />
			</button>
			<span v-else :class="styles.spacer" />
			<RouterLink
				:to="nodeLocation(props.node.path)"
				:class="[styles.link, within && styles.within]"
				:title="props.node.path"
				:data-testid="`tree-link-${props.node.path}`"
			>
				<Icon :name="group ? 'org' : 'repo'" :size="14" :class="styles.icon" />
				<span :class="styles.name">{{ props.node.slug }}</span>
				<span
					v-if="props.node.open_issues !== undefined"
					:class="[styles.count, props.node.open_issues === 0 && styles.none]"
					:title="`${props.node.open_issues} open ${props.node.open_issues === 1 ? 'issue' : 'issues'}`"
					:data-testid="`tree-count-${props.node.path}`"
				>{{ props.node.open_issues }}</span>
			</RouterLink>
		</div>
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
