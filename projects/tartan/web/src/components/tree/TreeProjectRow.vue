<script setup lang="ts">
/** A cuenv project in the sidebar tree: a link to its overview, expanding into its tabs. */
import { computed } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { joinPath, orgParam, projectLocation, scopeOf } from "../../lib/paths.ts";
import { projectTitle } from "../../lib/projects.ts";
import { projectKey, splitRepo, treeNav } from "../../lib/tree-nav.ts";
import type { ProjectInfo } from "../../lib/types.ts";
import Avatar from "../ds/Avatar.vue";
import Icon from "../ui/Icon.vue";
import TreeTabRows from "./TreeTabRows.vue";
import { indent, treeStyles as styles } from "./styles.ts";

const props = defineProps<{ repoPath: string; project: ProjectInfo; depth: number }>();
const route = useRoute();

const where = computed(() => splitRepo(props.repoPath));
const key = computed(() => projectKey(props.repoPath, props.project.name));
const expanded = computed(() => treeNav.isExpanded(key.value));
const title = computed(() => projectTitle(props.project));
/** The page is this project's: its overview, or one of its extensions' pages. */
const within = computed(() =>
	typeof route.params.repo === "string"
	&& route.params.project === props.project.name
	&& joinPath(orgParam(route.params), route.params.repo) === props.repoPath
);
const current = computed(() => within.value && route.name === "project");
</script>

<template>
	<li role="treeitem" :aria-expanded="expanded" :aria-current="current ? 'page' : undefined">
		<div :class="[styles.row, current && styles.current]" :style="indent(props.depth)">
			<button
				type="button"
				:class="styles.toggle"
				:aria-label="`${expanded ? 'Collapse' : 'Expand'} ${title}`"
				:data-testid="`tree-toggle-${key}`"
				@click="treeNav.toggle(key)"
			>
				<Icon :name="expanded ? 'chevron-down' : 'chevron-right'" :size="14" />
			</button>
			<RouterLink
				:to="projectLocation(where.org, where.repo, props.project.name)"
				:class="[styles.link, within && styles.within]"
				:title="props.project.root || '/'"
				:data-testid="`tree-project-${key}`"
			>
				<Avatar v-if="props.project.image" :name="props.project.name" :src="props.project.image" shape="square" size="xs" />
				<Icon v-else name="folder" :size="14" :class="styles.icon" />
				<span :class="styles.name">{{ title }}</span>
			</RouterLink>
		</div>
		<ul v-if="expanded" :class="styles.children" role="group">
			<TreeTabRows :org="where.org" :scopes="[scopeOf(where.repo, props.project.name)]" :depth="props.depth + 1" />
		</ul>
	</li>
</template>
