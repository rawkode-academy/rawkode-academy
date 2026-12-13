<script setup lang="ts">
/**
 * A monorepo's landing page (spec monorepo-projects): its cuenv projects, each with its root
 * path and the extensions installed on it, linking to the project's overview. A filter narrows
 * a long list by name or path.
 */
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { Avatar, Badge } from "../ds/index.ts";
import Icon from "../ui/Icon.vue";
import { projectLocation } from "../../lib/paths.ts";
import { compareProjects, projectTitle } from "../../lib/projects.ts";
import type { ProjectInfo } from "../../lib/types.ts";

const props = defineProps<{ org: string; repo: string; projects: ProjectInfo[] }>();

const filter = ref("");
const groups = computed(() => {
	const text = filter.value.trim().toLowerCase();
	const matches = props.projects.filter((p) =>
		!text || [p.name, p.root, projectTitle(p), p.group].some((field) => field?.toLowerCase().includes(text)),
	);
	const grouped = new Map<string, ProjectInfo[]>();
	for (const project of matches.sort(compareProjects)) {
		const group = project.group ?? "";
		const entries = grouped.get(group) ?? [];
		entries.push(project);
		grouped.set(group, entries);
	}
	return Array.from(grouped, ([name, projects]) => ({ name, projects }));
});

/** An extension's short name: its id's first label (`issues` for `issues.tartan.rawkode.academy`). */
const shortName = (id: string) => id.split(".")[0] ?? id;

const styles = {
	list: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		overflow: "hidden",
	}),
	head: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "space-between",
		gap: "3",
		px: { base: "4", md: "5" },
		minH: "12",
		py: "1.5",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		bg: "bg.subtle",
		fontSize: "sm",
		color: "fg.muted",
		fontWeight: "medium",
	}),
	filter: css({
		h: "8",
		px: "2.5",
		w: { base: "40", md: "64" },
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		fontSize: "sm",
		color: "fg.default",
		focusRing: "outside",
	}),
	rows: css({ "& > li + li": { borderTopWidth: "1px", borderColor: "border.subtle" } }),
	row: css({
		position: "relative",
		display: "flex",
		alignItems: "center",
		columnGap: "3.5",
		rowGap: "2",
		px: { base: "4", md: "5" },
		py: "3",
		transitionProperty: "background-color",
		transitionDuration: "fast",
		_hover: { bg: "bg.hover" },
	}),
	main: css({ display: "grid", gap: "0.5", minW: 0, flex: "1 1 10rem" }),
	link: css({
		fontWeight: "semibold",
		color: "fg.default",
		borderRadius: "sm",
		w: "fit-content",
		focusRing: "outside",
		_after: { content: '""', position: "absolute", inset: 0 },
		_hover: { textDecoration: "underline" },
	}),
	root: css({ fontFamily: "mono", fontSize: "sm", color: "fg.muted", overflowWrap: "anywhere" }),
	end: css({ display: "flex", alignItems: "center", gap: "1.5", flexWrap: "wrap", justifyContent: "flex-end" }),
	chevron: css({ color: "fg.subtle", flexShrink: 0, display: { base: "none", md: "block" } }),
	none: css({ px: "5", py: "4", fontSize: "sm", color: "fg.muted" }),
};
</script>

<template>
	<section :class="styles.list" aria-label="Projects" data-testid="project-index">
		<div :class="styles.head">
			<span>{{ props.projects.length }} projects</span>
			<input v-model="filter" type="search" :class="styles.filter" placeholder="Filter projects" aria-label="Filter projects" />
		</div>
		<section v-for="group in groups" :key="group.name">
			<h2 v-if="group.name || groups.length > 1" :class="styles.head">{{ group.name || "Ungrouped" }}</h2>
			<ul :class="styles.rows" role="list">
				<li v-for="project in group.projects" :key="project.name" :class="styles.row" :data-testid="`project-${project.name}`">
					<Avatar :name="projectTitle(project)" shape="square" size="md" />
					<div :class="styles.main">
						<RouterLink :to="projectLocation(props.org, props.repo, project.name)" :class="styles.link">{{ projectTitle(project) }}</RouterLink>
						<span :class="styles.root">{{ project.root || "/" }}</span>
					</div>
					<div :class="styles.end">
						<Badge v-for="installation in project.installations" :key="installation.extension_id" tone="neutral">
							{{ shortName(installation.extension_id) }}
						</Badge>
						<Icon name="chevron-right" :class="styles.chevron" />
					</div>
				</li>
			</ul>
		</section>
		<p v-if="!groups.length" :class="styles.none">No project matches “{{ filter }}”.</p>
	</section>
</template>
