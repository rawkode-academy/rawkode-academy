<script setup lang="ts">
/**
 * A monorepo's landing page (spec monorepo-projects): its cuenv projects, grouped with a
 * responsive group navigator, live filtering, open-issue sorting, and compact project cards
 * that strip shared group directory prefixes.
 */
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { segmented } from "styled-system/recipes";
import { Badge, Button, Kbd } from "../ds/index.ts";
import Avatar from "../ds/Avatar.vue";
import EmptyState from "../ui/EmptyState.vue";
import Icon from "../ui/Icon.vue";
import { palette } from "../../lib/command-palette.ts";
import { hueOf } from "../../lib/hue.ts";
import { projectLocation, repoParams } from "../../lib/paths.ts";
import {
	groupProjects,
	matchesProject,
	projectTitle,
	relativeProjectRoot,
	UNGROUPED_KEY,
	UNGROUPED_QUERY,
	type ProjectGroup,
} from "../../lib/projects.ts";
import type { ProjectInfo } from "../../lib/types.ts";

const ISSUES_EXT = "issues.tartan.rawkode.academy";

const props = defineProps<{ org: string; repo: string; projects: ProjectInfo[] }>();
const route = useRoute();
const router = useRouter();

const filter = ref("");
const filterInput = ref<HTMLInputElement>();
const onlyOpen = ref(false);
const sortBy = ref<"name" | "issues">("name");
const collapsed = ref(new Set<string>());

const hasGroups = computed(() => props.projects.some((p) => Boolean(p.group)));
const open = computed(() => props.projects.reduce((n, p) => n + (p.open_issues ?? 0), 0));
const allGroups = computed(() => groupProjects(props.projects, { sort: sortBy.value }));

const readGroupQuery = (): string | null => {
	const raw = typeof route.query.group === "string" ? route.query.group : null;
	if (raw === null) return null;
	const key = raw === UNGROUPED_QUERY ? UNGROUPED_KEY : raw;
	return allGroups.value.some((g) => g.key === key) ? key : null;
};

const selectedGroup = ref<string | null>(readGroupQuery());
watch(
	[() => route.query.group, () => allGroups.value.map((g) => g.key).join("\0")],
	() => {
		selectedGroup.value = readGroupQuery();
	},
);
watch(
	() => [props.org, props.repo],
	() => {
		selectedGroup.value = null;
		collapsed.value = new Set();
	},
);

const selectGroup = (key: string | null) => {
	selectedGroup.value = key;
	const query = { ...route.query };
	if (key === null) delete query.group;
	else query.group = key === UNGROUPED_KEY ? UNGROUPED_QUERY : key;
	void router.replace({ query });
};

const baseMatches = computed(() =>
	props.projects.filter((p) => (!onlyOpen.value || (p.open_issues ?? 0) > 0) && matchesProject(p, filter.value)),
);
const baseOpen = computed(() => baseMatches.value.reduce((n, p) => n + (p.open_issues ?? 0), 0));
const matchedGroups = computed(() => groupProjects(baseMatches.value, { sort: sortBy.value }));
const matchedByKey = computed(() => new Map<string, ProjectGroup>(matchedGroups.value.map((g) => [g.key, g])));

const visibleGroups = computed(() => {
	if (selectedGroup.value === null) return matchedGroups.value;
	const focused = matchedByKey.value.get(selectedGroup.value);
	return focused ? [focused] : [];
});

const visibleCount = computed(() => visibleGroups.value.reduce((n, g) => n + g.projects.length, 0));
const focusedLabel = computed(
	() => allGroups.value.find((g) => g.key === selectedGroup.value)?.label ?? "",
);

const isFiltering = computed(() => Boolean(filter.value.trim()) || onlyOpen.value || selectedGroup.value !== null);
const summaryText = computed(() => {
	if (isFiltering.value) {
		return `${visibleCount.value} of ${props.projects.length} projects`;
	}
	if (hasGroups.value) {
		const gc = allGroups.value.length;
		return `${props.projects.length} projects · ${gc} ${gc === 1 ? "group" : "groups"}`;
	}
	return `${props.projects.length} projects`;
});

const autoExpanded = computed(() => Boolean(filter.value.trim()) || onlyOpen.value || selectedGroup.value !== null);
const isExpanded = (key: string) => autoExpanded.value || !collapsed.value.has(key);
const toggleGroup = (key: string) => {
	const next = new Set(collapsed.value);
	if (next.has(key)) next.delete(key);
	else next.add(key);
	collapsed.value = next;
};
const allCollapsed = computed(
	() => visibleGroups.value.length > 0 && visibleGroups.value.every((g) => collapsed.value.has(g.key)),
);
const toggleAllGroups = () => {
	if (allCollapsed.value) {
		collapsed.value = new Set();
	} else {
		collapsed.value = new Set(visibleGroups.value.map((g) => g.key));
	}
};

const clearAllFilters = () => {
	filter.value = "";
	onlyOpen.value = false;
	if (selectedGroup.value !== null) selectGroup(null);
};

const onFilterEscape = (event: KeyboardEvent) => {
	if (filter.value) {
		event.stopPropagation();
		filter.value = "";
	} else {
		filterInput.value?.blur();
	}
};

const onGlobalKey = (event: KeyboardEvent) => {
	if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey || event.key !== "/") return;
	if (palette.open) return;
	const target = event.target as HTMLElement | null;
	if (
		target
		&& (["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName) || target.isContentEditable)
	) {
		return;
	}
	event.preventDefault();
	filterInput.value?.focus();
};
onMounted(() => document.addEventListener("keydown", onGlobalKey));
onBeforeUnmount(() => document.removeEventListener("keydown", onGlobalKey));

const hasIssues = (project: ProjectInfo) =>
	project.installations.some((i) => i.extension_id === ISSUES_EXT);
const issueLink = (project: ProjectInfo) => ({
	name: "project-extension",
	params: { ...repoParams(props.org, props.repo), project: project.name, ext: ISSUES_EXT, rest: [] },
});
const shortName = (id: string) => id.split(".")[0] ?? id;
const extensionSummary = (project: ProjectInfo) =>
	project.installations.map((i) => shortName(i.extension_id)).join(" · ");
const swatchColor = (key: string) =>
	key ? `var(--colors-label-${hueOf(key)}-solid)` : "var(--colors-border-strong)";

const seg = segmented();
const styles = {
	root: css({ display: "grid", gap: "4" }),
	toolbar: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "space-between",
		flexWrap: "wrap",
		gap: "2.5",
		px: { base: "3", md: "4" },
		py: "2.5",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
	}),
	controls: css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2", flex: "1 1 auto", minW: 0 }),
	searchWrap: css({
		position: "relative",
		display: "flex",
		alignItems: "center",
		flex: "1 1 14rem",
		maxW: { base: "full", md: "22rem" },
		minW: "12rem",
	}),
	searchIcon: css({ position: "absolute", left: "2.5", color: "fg.subtle", pointerEvents: "none" }),
	filter: css({
		w: "full",
		h: "8",
		pl: "8",
		pr: "8",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		fontSize: "sm",
		color: "fg.default",
		transitionProperty: "border-color, background-color, box-shadow",
		transitionDuration: "fast",
		_placeholder: { color: "fg.subtle" },
		_hover: { borderColor: "border.strong" },
		_focusVisible: {
			outline: "none",
			bg: "bg.surface",
			borderColor: "accent.solid",
			boxShadow: "0 0 0 3px token(colors.accent.ring)",
		},
		"&::-webkit-search-cancel-button": { display: "none" },
	}),
	searchRight: css({
		position: "absolute",
		right: "1.5",
		display: "inline-flex",
		alignItems: "center",
	}),
	clearBtn: css({
		display: "inline-grid",
		placeItems: "center",
		w: "5",
		h: "5",
		borderRadius: "sm",
		color: "fg.muted",
		cursor: "pointer",
		focusRing: "outside",
		_hover: { bg: "bg.muted", color: "fg.default" },
	}),
	kbdHint: css({ display: { base: "none", sm: "inline-flex" }, pointerEvents: "none" }),
	meta: css({ display: "flex", alignItems: "center", gap: "2", ml: "auto", flexWrap: "wrap" }),
	summary: css({ fontSize: "sm", color: "fg.muted", fontWeight: "medium", whiteSpace: "nowrap" }),
	workspace: css({ display: "grid", gridTemplateColumns: "minmax(0, 1fr)", gap: "5", alignItems: "start" }),
	withRail: css({ xl: { gridTemplateColumns: "15rem minmax(0, 1fr)", gap: "6" } }),
	nav: css({
		display: "flex",
		alignItems: "center",
		gap: "1.5",
		overflowX: "auto",
		scrollbarWidth: "none",
		pb: "0.5",
		xl: {
			position: "sticky",
			top: "4rem",
			maxH: "calc(100dvh - 5.5rem)",
			overflowY: "auto",
			flexDirection: "column",
			alignItems: "stretch",
			gap: "0.5",
			p: "2",
			bg: "bg.surface",
			borderWidth: "1px",
			borderColor: "border.default",
			borderRadius: "xl",
			boxShadow: "xs",
		},
	}),
	navDivider: css({
		display: "none",
		xl: { display: "block", h: "1px", my: "1", mx: "1", bg: "border.subtle", flexShrink: 0 },
	}),
	navBtn: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		flexShrink: 0,
		h: "8",
		px: "2.5",
		borderRadius: "full",
		borderWidth: "1px",
		borderColor: "border.default",
		bg: "bg.surface",
		color: "fg.muted",
		fontSize: "sm",
		fontWeight: "medium",
		cursor: "pointer",
		whiteSpace: "nowrap",
		transitionProperty: "background-color, border-color, color",
		transitionDuration: "fast",
		focusRing: "outside",
		_hover: { bg: "bg.hover", borderColor: "border.strong", color: "fg.default" },
		"&[aria-current=true]": {
			bg: "accent.subtle",
			borderColor: "accent.border",
			color: "accent.fg",
			fontWeight: "semibold",
		},
		xl: {
			w: "full",
			justifyContent: "flex-start",
			borderRadius: "md",
			borderColor: "transparent",
			bg: "transparent",
			px: "2",
			_hover: { bg: "bg.hover", borderColor: "transparent", color: "fg.default" },
			"&[aria-current=true]": {
				bg: "accent.subtle",
				borderColor: "transparent",
				color: "accent.fg",
			},
		},
	}),
	swatch: css({ w: "2", h: "2", borderRadius: "xs", flexShrink: 0 }),
	navLabel: css({
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		xl: { flex: "1", minW: "0", textAlign: "left" },
	}),
	navMetrics: css({ display: "inline-flex", alignItems: "center", gap: "1.5", flexShrink: 0, ml: "1", xl: { ml: "auto" } }),
	navIssues: css({ fontSize: "xs", fontWeight: "medium", color: "success.fg" }),
	navCount: css({ fontSize: "xs", color: "fg.subtle" }),
	navZero: css({ opacity: 0.45 }),
	content: css({ display: "grid", gap: "6", minW: 0 }),
	groupSection: css({ display: "grid", gap: "2.5", minW: 0 }),
	groupHeader: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		minH: "8",
		flexWrap: "wrap",
	}),
	collapseBtn: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		px: "1",
		py: "0.5",
		ml: "-1",
		borderRadius: "md",
		color: "fg.default",
		cursor: "pointer",
		focusRing: "outside",
		_hover: { bg: "bg.hover" },
	}),
	groupChevron: css({ color: "fg.subtle" }),
	groupTitle: css({ fontSize: "md", fontWeight: "semibold", color: "fg.default", letterSpacing: "-0.01em" }),
	groupCount: css({ fontSize: "sm", color: "fg.muted" }),
	commonRoot: css({
		display: { base: "none", sm: "inline" },
		fontFamily: "mono",
		fontSize: "xs",
		color: "fg.subtle",
		bg: "bg.subtle",
		px: "1.5",
		py: "0.5",
		borderRadius: "sm",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		maxW: "24rem",
	}),
	groupEnd: css({ display: "flex", alignItems: "center", gap: "2", ml: "auto" }),
	grid: css({
		display: "grid",
		gridTemplateColumns: "repeat(auto-fill, minmax(16.5rem, 1fr))",
		gap: "2.5",
	}),
	card: css({
		position: "relative",
		display: "grid",
		gap: "1",
		alignContent: "space-between",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		px: "3.5",
		py: "2.5",
		minW: 0,
		boxShadow: "xs",
		transitionProperty: "background-color, border-color",
		transitionDuration: "fast",
		_hover: { bg: "bg.hover", borderColor: "border.strong" },
	}),
	cardTop: css({ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: "2", minW: 0 }),
	cardLink: css({
		flex: "1",
		fontWeight: "semibold",
		fontSize: "md",
		color: "fg.default",
		borderRadius: "sm",
		minW: 0,
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		focusRing: "outside",
		_after: { content: '""', position: "absolute", inset: 0 },
		_hover: { textDecoration: "underline" },
	}),
	issuesLink: css({
		position: "relative",
		zIndex: 1,
		flexShrink: 0,
		borderRadius: "sm",
		focusRing: "outside",
		_hover: { opacity: 0.85 },
	}),
	cardBottom: css({ display: "flex", alignItems: "baseline", justifyContent: "space-between", gap: "2", minW: 0 }),
	cardRoot: css({
		fontFamily: "mono",
		fontSize: "xs",
		color: "fg.muted",
		minW: 0,
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
	}),
	cardExts: css({
		fontSize: "xs",
		color: "fg.subtle",
		whiteSpace: "nowrap",
		flexShrink: 0,
	}),
};
</script>

<template>
	<section :class="styles.root" aria-label="Projects" data-testid="project-index">
		<div :class="styles.toolbar">
			<div :class="styles.controls">
				<div :class="styles.searchWrap">
					<Icon name="search" :size="14" :class="styles.searchIcon" />
					<input
						ref="filterInput"
						v-model="filter"
						type="search"
						:class="styles.filter"
						:placeholder="selectedGroup !== null ? `Filter in ${focusedLabel}…` : 'Filter projects…'"
						aria-label="Filter projects"
						@keydown.escape="onFilterEscape"
					/>
					<span :class="styles.searchRight">
						<button
							v-if="filter"
							type="button"
							:class="styles.clearBtn"
							aria-label="Clear filter"
							@click="filter = ''"
						>
							<Icon name="x" :size="12" />
						</button>
						<Kbd v-else :keys="['/']" :class="styles.kbdHint" aria-hidden="true" />
					</span>
				</div>

				<Button
					v-if="open || onlyOpen"
					icon="issue-open"
					size="sm"
					:aria-pressed="onlyOpen"
					:variant="onlyOpen ? 'solid' : 'outline'"
					@click="onlyOpen = !onlyOpen"
				>
					{{ open }} open {{ open === 1 ? "issue" : "issues" }}
				</Button>

				<div v-if="open > 0" :class="seg.root" role="radiogroup" aria-label="Sort projects">
					<button
						type="button"
						role="radio"
						:aria-checked="sortBy === 'name'"
						:class="seg.item"
						@click="sortBy = 'name'"
					>
						Name
					</button>
					<button
						type="button"
						role="radio"
						:aria-checked="sortBy === 'issues'"
						:class="seg.item"
						@click="sortBy = 'issues'"
					>
						Issues
					</button>
				</div>
			</div>

			<div :class="styles.meta">
				<Button
					v-if="selectedGroup === null && visibleGroups.length > 1 && !filter.trim() && !onlyOpen"
					size="xs"
					variant="ghost"
					@click="toggleAllGroups"
				>
					{{ allCollapsed ? "Expand all" : "Collapse all" }}
				</Button>
				<span :class="styles.summary" data-numeric>{{ summaryText }}</span>
			</div>
		</div>

		<div :class="[styles.workspace, hasGroups && styles.withRail]">
			<nav v-if="hasGroups" :class="styles.nav" aria-label="Project groups" data-testid="project-groups">
				<button
					type="button"
					:class="styles.navBtn"
					:aria-current="selectedGroup === null ? 'true' : undefined"
					@click="selectGroup(null)"
				>
					<Icon name="folder" :size="14" />
					<span :class="styles.navLabel">All projects</span>
					<span :class="styles.navMetrics">
						<span v-if="baseOpen > 0" :class="styles.navIssues" data-numeric>{{ baseOpen }}</span>
						<span :class="styles.navCount" data-numeric>{{ baseMatches.length }}</span>
					</span>
				</button>
				<span :class="styles.navDivider" aria-hidden="true" />
				<button
					v-for="g in allGroups"
					:key="g.key"
					type="button"
					:class="styles.navBtn"
					:aria-current="selectedGroup === g.key ? 'true' : undefined"
					@click="selectGroup(g.key)"
				>
					<span :class="styles.swatch" :style="{ background: swatchColor(g.key) }" aria-hidden="true" />
					<span :class="styles.navLabel" :title="g.label">{{ g.label }}</span>
					<span :class="[styles.navMetrics, !(matchedByKey.get(g.key)?.projects.length) && styles.navZero]">
						<span
							v-if="(matchedByKey.get(g.key)?.openIssues ?? 0) > 0"
							:class="styles.navIssues"
							data-numeric
						>{{ matchedByKey.get(g.key)?.openIssues }}</span>
						<span :class="styles.navCount" data-numeric>{{ matchedByKey.get(g.key)?.projects.length ?? 0 }}</span>
					</span>
				</button>
			</nav>

			<div :class="styles.content">
				<template v-if="visibleGroups.length > 0">
					<section v-for="group in visibleGroups" :key="group.key" :class="styles.groupSection">
						<div v-if="selectedGroup !== null" :class="styles.groupHeader">
							<Button size="xs" variant="ghost" icon="arrow-left" @click="selectGroup(null)">
								All groups
							</Button>
							<span :class="styles.swatch" :style="{ background: swatchColor(group.key) }" aria-hidden="true" />
							<h2 :class="styles.groupTitle">{{ group.label }}</h2>
							<span :class="styles.groupCount" data-numeric>{{ group.projects.length }}</span>
							<code v-if="group.commonRoot" :class="styles.commonRoot" :title="group.commonRoot">{{ group.commonRoot }}</code>
							<div :class="styles.groupEnd">
								<Badge v-if="group.openIssues > 0" tone="success" icon="issue-open">
									{{ group.openIssues }} open
								</Badge>
							</div>
						</div>

						<div v-else-if="group.key || visibleGroups.length > 1" :class="styles.groupHeader">
							<button
								type="button"
								:class="styles.collapseBtn"
								:aria-expanded="isExpanded(group.key)"
								@click="toggleGroup(group.key)"
							>
								<Icon
									:name="isExpanded(group.key) ? 'chevron-down' : 'chevron-right'"
									:size="14"
									:class="styles.groupChevron"
								/>
								<span :class="styles.swatch" :style="{ background: swatchColor(group.key) }" aria-hidden="true" />
								<h2 :class="styles.groupTitle">{{ group.label }}</h2>
							</button>
							<span :class="styles.groupCount" data-numeric>{{ group.projects.length }}</span>
							<code v-if="group.commonRoot" :class="styles.commonRoot" :title="group.commonRoot">{{ group.commonRoot }}</code>
							<div :class="styles.groupEnd">
								<Badge v-if="group.openIssues > 0" tone="success" icon="issue-open">
									{{ group.openIssues }} open
								</Badge>
								<Button
									v-if="visibleGroups.length > 1"
									size="xs"
									variant="ghost"
									:aria-label="`Focus ${group.label}`"
									@click="selectGroup(group.key)"
								>
									Only
								</Button>
							</div>
						</div>

						<ul v-if="isExpanded(group.key)" :class="styles.grid" role="list">
							<li
								v-for="project in group.projects"
								:key="project.name"
								:class="styles.card"
								:data-testid="`project-${project.name}`"
							>
								<div :class="styles.cardTop">
									<Avatar v-if="project.image" :name="projectTitle(project)" :src="project.image" shape="square" size="xs" />
									<RouterLink
										:to="projectLocation(props.org, props.repo, project.name)"
										:class="styles.cardLink"
										:title="projectTitle(project)"
									>{{ projectTitle(project) }}</RouterLink>
									<RouterLink
										v-if="hasIssues(project) && project.open_issues"
										:class="styles.issuesLink"
										:to="issueLink(project)"
										:aria-label="`Open issues in ${projectTitle(project)} (${project.open_issues})`"
									>
										<Badge tone="success" icon="issue-open">{{ project.open_issues }}</Badge>
									</RouterLink>
								</div>
								<div :class="styles.cardBottom">
									<span :class="styles.cardRoot" :title="project.root || '/'">
										{{ relativeProjectRoot(project.root, group.commonRoot) }}
									</span>
									<span v-if="extensionSummary(project)" :class="styles.cardExts">
										{{ extensionSummary(project) }}
									</span>
								</div>
							</li>
						</ul>
					</section>
				</template>

				<EmptyState
					v-else-if="selectedGroup !== null && baseMatches.length > 0"
					icon="search"
					:title="`No matches in ${focusedLabel}`"
					:description="filter ? `Nothing in ${focusedLabel} matches “${filter}”.` : `No projects with open issues in ${focusedLabel}.`"
				>
					<Button variant="solid" size="sm" @click="selectGroup(null)">
						Show {{ baseMatches.length }} {{ baseMatches.length === 1 ? "match" : "matches" }} in all groups
					</Button>
					<Button v-if="filter || onlyOpen" size="sm" @click="clearAllFilters">Clear filters</Button>
				</EmptyState>

				<EmptyState
					v-else
					icon="search"
					:title="filter ? `No project matches “${filter}”` : 'No projects have open issues'"
					:description="isFiltering ? 'Try a broader filter or clear the current constraints.' : undefined"
				>
					<Button v-if="isFiltering" size="sm" @click="clearAllFilters">Clear filters</Button>
				</EmptyState>
			</div>
		</div>
	</section>
</template>
