<script setup lang="ts">
/**
 * A node of the tree at its path (`/acme/platform` or `/acme/platform/api`): the tree API says
 * whether it is a group, shown with its children, or a repository, shown with its overview.
 * With `settings` either shows its settings instead (`/acme/platform/-/settings`).
 */
import { computed, defineAsyncComponent, watch } from "vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { Skeleton } from "../components/ds/index.ts";
import { isNotFound, repoFromNode } from "../lib/api.ts";
import { nodeRead } from "../lib/page-reads.ts";
import { nodeLocation, splitPath } from "../lib/paths.ts";
import { useResource } from "../lib/resource.ts";
import { settings } from "../lib/settings.ts";
import { treeNav } from "../lib/tree-nav.ts";
import GroupView from "./GroupView.vue";

const RepoLayout = defineAsyncComponent({
	loader: () => import("./RepoLayout.vue"),
	loadingComponent: Skeleton,
	delay: 0,
});

const props = defineProps<{ path: string; settings?: boolean }>();

const node = useResource((signal) => nodeRead.take(signal, props.path), [() => props.path, () => settings.sandbox]);
/** The node, once the one loaded is the one asked for. */
const current = computed(() => (node.data.value?.path === props.path ? node.data.value : undefined));
// The group response contains the same children the sidebar would request.
watch(current, (value) => {
	if (value?.kind === "group") treeNav.remember(value.path, value.children ?? []);
});
const parent = computed(() => splitPath(props.path).org);
const place = computed(() => splitPath(props.path));
const repoInfo = computed(() => current.value?.kind === "repo" ? repoFromNode(current.value, place.value.org) : undefined);
</script>

<template>
	<MissingNotice
		v-if="isNotFound(node.error.value)"
		:what="props.path"
		:back="nodeLocation(parent)"
		:back-label="parent ? `Back to ${parent}` : 'All groups'"
	/>
	<ProblemAlert v-else-if="node.error.value" :error="node.error.value" @retry="node.reload()" />
	<GroupView v-else-if="current?.kind === 'group'" :path="props.path" :node="current" :settings="props.settings" @changed="node.reload()" />
	<RepoLayout v-else-if="repoInfo" :org="place.org" :repo="place.repo" :resolved="repoInfo" :overview="!props.settings" :settings="props.settings" />
	<Skeleton v-else :rows="3" variant="page" />
</template>
