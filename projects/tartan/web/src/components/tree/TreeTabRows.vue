<script setup lang="ts">
/**
 * The tabs a scope's installations contribute to the `repo.tab` slot, as sidebar tree rows: the
 * same entries, titles, icons and badges as the scope's header, loaded from the same registry.
 */
import { computed, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { registry } from "../../lib/client.ts";
import { basePath, pagePath, tabs as tabsOf } from "../../lib/contributions.ts";
import { iconFor } from "../../lib/icons.ts";
import { Icon } from "../ds/index.ts";
import { leafIndent, treeStyles as styles } from "./styles.ts";

const props = defineProps<{ org: string; scopes: string[]; depth: number }>();
const route = useRoute();

// Keyed by value: a parent passes a new array on every render.
watch(
	() => props.scopes.join("\u0000"),
	() => props.scopes.forEach((scope) => void registry.ensure(props.org, scope)),
	{ immediate: true },
);

const loading = computed(() => props.scopes.some((scope) => !registry.get(props.org, scope) && registry.loading(props.org, scope)));
const rows = computed(() =>
	props.scopes.flatMap((scope) => {
		const all = registry.get(props.org, scope);
		return tabsOf(all).map((tab) => ({
			key: `${scope}/${tab.extension}/${tab.id}`,
			title: tab.title ?? tab.extensionName,
			icon: iconFor(tab.icon),
			badge: tab.badge,
			to: pagePath(basePath(all, props.org, scope, tab.extension), tab),
		}));
	})
);
const current = (to: string) => route.path === to || route.path.startsWith(`${to}/`);
</script>

<template>
	<li v-if="loading && rows.length === 0" :class="styles.muted" :style="leafIndent(props.depth)">Loading…</li>
	<li v-else-if="rows.length === 0" :class="styles.muted" :style="leafIndent(props.depth)">No extension pages</li>
	<li v-for="tab in rows" :key="tab.key" role="treeitem" :aria-current="current(tab.to) ? 'page' : undefined">
		<div :class="[styles.row, current(tab.to) && styles.current]" :style="leafIndent(props.depth)">
			<RouterLink :to="tab.to" :class="styles.link" :data-testid="`tree-tab-${tab.to}`">
				<Icon :name="tab.icon" :size="14" :class="styles.icon" />
				<span :class="styles.name">{{ tab.title }}</span>
				<span v-if="tab.badge !== undefined && tab.badge !== null" :class="styles.count" data-numeric>{{ tab.badge }}</span>
			</RouterLink>
		</div>
	</li>
</template>
