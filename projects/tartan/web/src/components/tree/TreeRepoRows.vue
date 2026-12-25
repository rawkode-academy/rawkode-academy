<script setup lang="ts">
/**
 * What an expanded repository shows in the sidebar tree. With two or more cuenv projects: its
 * projects, under a folder per cuenv group (ungrouped ones last), each expanding into the tabs
 * its own installations contribute to the `repo.tab` slot. With one project or none: the tabs of
 * the repository and of its single project, as its header shows them. The tree is the project
 * index: every row links to a project's overview or an extension's page.
 */
import { computed, watch } from "vue";
import { useRoute } from "vue-router";
import { joinPath, orgParam, scopeOf } from "../../lib/paths.ts";
import { groupProjects } from "../../lib/projects.ts";
import { groupKey, projectKey, splitRepo, treeNav } from "../../lib/tree-nav.ts";
import { Icon } from "../ds/index.ts";
import TreeProjectRow from "./TreeProjectRow.vue";
import TreeTabRows from "./TreeTabRows.vue";
import { indent, leafIndent, treeStyles as styles } from "./styles.ts";

const props = defineProps<{ repoPath: string; depth: number }>();
const route = useRoute();

const where = computed(() => splitRepo(props.repoPath));
const listing = computed(() => treeNav.projects(props.repoPath));
const projects = computed(() => listing.value.projects ?? []);
/** With two or more projects the repository is shown project first, as its pages are. */
const focused = computed(() => projects.value.length >= 2);

const groups = computed(() => groupProjects(projects.value));
const grouped = computed(() => groups.value.filter((g) => g.key !== ""));
const ungrouped = computed(() => groups.value.find((g) => g.key === "")?.projects ?? []);

/** The tabs of the repository and, when it has exactly one, its project's. */
const ownScopes = computed(() => {
	const single = projects.value.length === 1 ? projects.value[0]!.name : null;
	return single ? [where.value.repo, scopeOf(where.value.repo, single)] : [where.value.repo];
});

// The page's project stays in view: its cuenv group and its row open with it.
const activeProject = computed(() => {
	if (typeof route.params.repo !== "string" || typeof route.params.project !== "string") return null;
	return joinPath(orgParam(route.params), route.params.repo) === props.repoPath ? route.params.project : null;
});
watch(
	[activeProject, projects],
	([name]) => {
		if (!name) return;
		const group = projects.value.find((p) => p.name === name)?.group;
		treeNav.open(...(group ? [groupKey(props.repoPath, group)] : []), projectKey(props.repoPath, name));
	},
	{ immediate: true },
);
</script>

<template>
	<ul :class="styles.children" role="group" :data-testid="`tree-repo-${props.repoPath}`">
		<li v-if="listing.loading && !listing.projects" :class="styles.muted" :style="leafIndent(props.depth)">Loading…</li>
		<li v-else-if="listing.error" :class="styles.muted" :style="leafIndent(props.depth)">Could not list projects.</li>
		<template v-else-if="focused">
			<li
				v-for="group in grouped"
				:key="group.key"
				role="treeitem"
				:aria-expanded="treeNav.isExpanded(groupKey(props.repoPath, group.key))"
			>
				<div :class="styles.row" :style="indent(props.depth)">
					<button
						type="button"
						:class="styles.toggle"
						:aria-label="`${treeNav.isExpanded(groupKey(props.repoPath, group.key)) ? 'Collapse' : 'Expand'} ${group.label}`"
						:data-testid="`tree-toggle-${groupKey(props.repoPath, group.key)}`"
						@click="treeNav.toggle(groupKey(props.repoPath, group.key))"
					>
						<Icon :name="treeNav.isExpanded(groupKey(props.repoPath, group.key)) ? 'chevron-down' : 'chevron-right'" :size="14" />
					</button>
					<button type="button" :class="styles.label" tabindex="-1" @click="treeNav.toggle(groupKey(props.repoPath, group.key))">
						<Icon name="folder" :size="14" :class="styles.icon" />
						<span :class="styles.name">{{ group.label }}</span>
						<span :class="styles.count" data-numeric>{{ group.projects.length }}</span>
					</button>
				</div>
				<ul v-if="treeNav.isExpanded(groupKey(props.repoPath, group.key))" :class="styles.children" role="group">
					<TreeProjectRow v-for="project in group.projects" :key="project.name" :repo-path="props.repoPath" :project="project" :depth="props.depth + 1" />
				</ul>
			</li>
			<TreeProjectRow v-for="project in ungrouped" :key="project.name" :repo-path="props.repoPath" :project="project" :depth="props.depth" />
		</template>
		<TreeTabRows v-else :org="where.org" :scopes="ownScopes" :depth="props.depth" />
	</ul>
</template>
