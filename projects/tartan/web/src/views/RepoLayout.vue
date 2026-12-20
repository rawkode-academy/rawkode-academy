<script setup lang="ts">
/** A repository: its header and tabs, and the identity and extensions its pages share. */
import { compareProjects, projectOption } from "../lib/projects.ts";
import { computed, nextTick, provide, ref, watch } from "vue";
import { RouterLink, RouterView, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { tabs as tabsRecipe } from "styled-system/recipes";
import { Badge, Button, Picker, Popover } from "../components/ds/index.ts";
import type { Option } from "../components/ds/types.ts";
import AgentSetup from "../components/AgentSetup.vue";
import ProjectMap from "../components/projects/ProjectMap.vue";
import ProjectIndex from "../components/projects/ProjectIndex.vue";
import CopyButton from "../components/ui/CopyButton.vue";
import Avatar from "../components/ds/Avatar.vue";
import Icon from "../components/ui/Icon.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import CommandMenu from "../components/ext/CommandMenu.vue";
import PageDialog from "../components/ext/PageDialog.vue";
import DeleteNodeDialog from "../components/DeleteNodeDialog.vue";
import { hasRight } from "../lib/account.ts";
import RepoOverview from "./RepoOverview.vue";
import { isNotFound } from "../lib/api.ts";
import { client, registry } from "../lib/client.ts";
import { basePath, type Contribution, pagePath, resolveAlias, tabs as tabsOf } from "../lib/contributions.ts";
import { iconFor } from "../lib/icons.ts";
import { repoContextKey } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import type { ConfigStatus, RepoView } from "../lib/types.ts";
import type { Refs } from "../lib/code.ts";
import { refsRead } from "../lib/page-reads.ts";
import { settings } from "../lib/settings.ts";
import { ancestry, joinPath, nodeLocation, projectLocation, repoLocation, repoParams, scopeOf, unscope } from "../lib/paths.ts";

/** `overview`: show the repository's overview (its path's own page) instead of a routed page. */
const props = defineProps<{ org: string; repo: string; overview?: boolean; resolved?: RepoView }>();
const route = useRoute();
const router = useRouter();

const org = computed(() => props.org);
const repo = computed(() => props.repo);
const sources = [() => props.org, () => props.repo, () => settings.sandbox];
// The canonical overview has already fetched this exact tree endpoint and checked access.
const info = useResource(async (signal) => props.resolved ?? client.getRepo(props.org, props.repo, signal),
	[...sources, () => props.resolved]);

// The landing page shares these reads between project status, branch signatures and code.
const overviewSources = [...sources, () => props.overview];
const refs = useResource<Refs>(async (signal) => props.overview
	? refsRead.take(signal, props.org, props.repo) : { head: null }, overviewSources);
const config = useResource<ConfigStatus>(async (signal) => props.overview
	? client.configStatus(props.org, props.repo, signal) : { pending: null, applied: null }, overviewSources);

// Older gateways may have no project endpoint. Surface other failures separately.
const projects = useResource(async (signal) => {
	try {
		return await client.listProjects(props.org, props.repo, signal);
	} catch (error) {
		if (signal.aborted || !isNotFound(error)) throw error;
		return [];
	}
}, sources);
const projectList = computed(() => projects.data.value ?? []);
/** With two or more projects the repository is shown project first. */
const focused = computed(() => projectList.value.length >= 2);
/** With one project, its tabs join the repository's. */
const single = computed(() => (projectList.value.length === 1 ? projectList.value[0]! : null));
const project = computed(() => (typeof route.params.project === "string" ? route.params.project : null));
const currentProject = computed(() => projectList.value.find((p) => p.name === project.value) ?? null);
const unknownProject = computed(() => project.value !== null && projects.data.value !== undefined && !currentProject.value);

/** Where this page's installations are: the repository's own, or its project's. */
const scope = computed(() => scopeOf(props.repo, project.value));
const scopeSources = [...sources, () => project.value];
// The project listing already includes each project's installations. Only the
// repository overview and its admin controls need the separate repository list.
const needsExtensions = computed(() => !project.value && (props.overview || hasRight("admin")));
const extensions = useResource(async (signal) => {
	if (!needsExtensions.value) return [];
	return client.listExtensions(props.org, props.repo, signal);
}, [...sources, needsExtensions]);
// The contributions: listed once per scope, and again when stale.
watch(scopeSources, () => void registry.ensure(props.org, scope.value), { immediate: true });
const contributions = computed(() => registry.get(props.org, scope.value));
/** The scopes whose tabs the header shows: the current project's, or the repository's and its single project's. */
const tabScopes = computed(() => {
	if (project.value && !single.value) return [scope.value];
	return single.value ? [props.repo, scopeOf(props.repo, single.value.name)] : [props.repo];
});
watch([tabScopes, () => settings.sandbox], () => {
	for (const s of tabScopes.value) void registry.ensure(props.org, s);
}, { immediate: true });
const refreshExtensions = () => {
	void extensions.reload();
	void projects.reload();
	for (const s of new Set([scope.value, ...tabScopes.value])) void registry.refresh(props.org, s);
};

provide(repoContextKey, { org, repo, info, projects, project, scope, extensions, contributions, refreshExtensions });

/** The project switcher's choices: the repository's own installations, then each project. */
const REPOSITORY = "";
const hasGroups = computed(() => projectList.value.some((p) => Boolean(p.group)));
const switcherOptions = computed<Option[]>(() => [
	{ value: REPOSITORY, label: "Repository", icon: "repo", description: "Its own installations" },
	...[...projectList.value].sort(compareProjects).map((p) => projectOption(p, hasGroups.value)),
]);
const switched = computed({
	get: () => project.value ?? REPOSITORY,
	set: (name: string | string[] | undefined) => {
		const next = typeof name === "string" ? name : REPOSITORY;
		if (next === (project.value ?? REPOSITORY)) return;
		void router.push(next ? projectLocation(props.org, props.repo, next) : repoLocation(props.org, props.repo));
	},
});
/** The code tab: the project's directory on `main` (where projects are found), or the repository's. */
const codeLocation = computed(() => ({
	name: "code-tree",
	params: {
		...repoParams(props.org, props.repo),
		rest: focused.value && currentProject.value?.root ? ["main", ...currentProject.value.root.split("/")] : [],
	},
}));

/** The extension the current page belongs to, if any. */
const currentExtension = computed(() => {
	if (typeof route.params.ext === "string") return route.params.ext;
	return typeof route.params.alias === "string" ? resolveAlias(contributions.value, route.params.alias) : null;
});
type Tab = Contribution & { scope: string };
const tabs = computed<Tab[]>(() =>
	tabScopes.value.flatMap((s) => tabsOf(registry.get(props.org, s)).map((tab) => ({ ...tab, scope: s })))
);
const tabPath = (tab: Tab) => pagePath(basePath(registry.get(props.org, tab.scope), props.org, tab.scope, tab.extension), tab);
const active = (tab: Tab) => unscope(tab.scope).project === project.value && currentExtension.value === tab.extension;
const onOverview = computed(() => (focused.value && project.value ? route.name === "project" : props.overview));

/** On a narrow screen the tabs scroll: keep the current one in view, also once extension tabs load. */
const tabNav = ref<HTMLElement>();
watch(
	() => [route.fullPath, tabs.value.length],
	() => void nextTick(() => tabNav.value?.querySelector("[aria-current=page]")?.scrollIntoView?.({ block: "nearest", inline: "nearest" })),
	{ flush: "post" },
);

const tabStyles = tabsRecipe();
const cloneOpen = ref(false);
const githubOpen = ref(false);
const deleting = ref(false);
/** Issues can be imported only into a repository that runs Issues. */
const runsIssues = computed(() => {
	const installed = project.value ? currentProject.value?.installations : extensions.data.value;
	return installed?.some((i) => i.extension_id === "issues.tartan.rawkode.academy");
});
const styles = {
	head: css({ mb: { base: "5", md: "6" }, display: "grid", gridTemplateColumns: "minmax(0, 1fr)", gap: { base: "3", md: "4" } }),
	titleRow: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "minmax(0, 1fr) fit-content(60%)" },
		alignItems: "center",
		gap: "3",
		minW: 0,
	}),
	identity: css({ display: "flex", alignItems: "center", gap: "3", minW: 0 }),
	avatar: css({ flexShrink: 0 }),
	switcher: css({ minW: "0", maxW: "full" }),
	title: css({
		display: "flex",
		alignItems: "baseline",
		flexWrap: "wrap",
		columnGap: "1.5",
		minW: 0,
		fontSize: { base: "xl", md: "2xl" },
		fontWeight: "semibold",
		letterSpacing: "-0.015em",
		overflowWrap: "anywhere",
	}),
	orgPart: css({ color: "fg.muted", fontWeight: "normal", _hover: { color: "accent.fg" } }),
	slash: css({ color: "fg.subtle", fontWeight: "normal" }),
	pool: css({ flexShrink: 0, display: { base: "none", sm: "inline-flex" } }),
	actions: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "center",
		justifyContent: { base: "flex-start", lg: "flex-end" },
		gap: "2",
		minW: 0,
		_empty: { display: "none" },
	}),
	cloneBody: css({ display: "grid", gap: "2" }),
	cloneLabel: css({ fontSize: "sm", color: "fg.muted" }),
	cloneField: css({
		display: "flex",
		alignItems: "center",
		gap: "1",
		pl: "2.5",
		pr: "1",
		h: "9",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		minW: 0,
	}),
	url: css({
		flex: 1,
		minW: 0,
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.default",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		userSelect: "all",
	}),
	cloneHint: css({ fontSize: "sm", color: "fg.subtle", "& code": { fontFamily: "mono", color: "fg.muted" } }),
	tabRow: css({
		display: "flex",
		// With the tabs in two rows, Commands sits on the last.
		alignItems: { base: "center", lg: "flex-end" },
		gap: "2",
		minW: 0,
		boxShadow: "inset 0 -1px 0 token(colors.border.default)",
	}),
	// On a wide screen every tab stays visible, in more rows when needed; below that they scroll.
	tabs: css({
		flex: 1,
		minW: 0,
		boxShadow: "none !important",
		flexWrap: { lg: "wrap" },
		overflowX: { lg: "visible" },
	}),
	tabIcon: css({ color: "fg.subtle", "[aria-current=page] > &": { color: "fg.default" } }),
	count: css({
		minW: "5",
		h: "5",
		px: "1.5",
		display: "inline-grid",
		placeItems: "center",
		borderRadius: "sm",
		bg: "bg.muted",
		color: "fg.muted",
		fontSize: "xs",
		fontWeight: "medium",
		fontVariantNumeric: "tabular-nums",
	}),
	commands: css({ flexShrink: 0, pb: { lg: "1" } }),
};
</script>

<template>
	<MissingNotice
		v-if="isNotFound(info.error.value)"
		:what="joinPath(props.org, props.repo)"
		:back="nodeLocation(props.org)"
		:back-label="props.org ? `Back to ${props.org}` : 'All groups'"
	/>
	<ProblemAlert v-else-if="info.error.value" :error="info.error.value" @retry="info.reload()" />
	<MissingNotice
		v-else-if="unknownProject"
		:what="`project ${project} in ${joinPath(props.org, props.repo)}`"
		:back="repoLocation(props.org, props.repo)"
		:back-label="`Back to ${props.repo}`"
	/>
	<template v-else>
		<header :class="styles.head">
			<div :class="styles.titleRow">
				<div :class="styles.identity" data-testid="repo-identity">
					<Avatar :class="styles.avatar" :name="joinPath(props.org, props.repo)" :src="(focused && currentProject?.image) || info.data.value?.image" shape="square" size="lg" />
					<h1 :class="styles.title">
						<template v-for="group in ancestry(props.org)" :key="group.path">
							<RouterLink :to="nodeLocation(group.path)" :class="styles.orgPart">{{ group.slug }}</RouterLink>
							<span :class="styles.slash" aria-hidden="true">/</span>
						</template>
						<RouterLink v-if="focused && project" :to="repoLocation(props.org, props.repo)" :class="styles.orgPart">{{ props.repo }}</RouterLink>
						<span v-else>{{ props.repo }}</span>
					</h1>
					<Badge v-if="info.data.value?.hosted_in" :class="styles.pool" tone="neutral">pool {{ info.data.value.hosted_in }}</Badge>
				</div>
				<div :class="styles.actions" data-testid="repo-actions">
					<span v-if="focused" :class="styles.switcher" data-testid="project-switcher">
						<Picker v-model="switched" :options="switcherOptions" label="Project" width="22rem" />
					</span>
					<AgentSetup v-if="!settings.sandbox" :org="props.org" :repo="props.repo" :project="project" />
					<Popover v-if="info.data.value" v-model:open="cloneOpen" title="Clone" align="end" width="26rem">
						<template #trigger>
							<Button size="sm" variant="outline" icon="download" icon-end="chevron-down">Clone</Button>
						</template>
						<div :class="styles.cloneBody">
							<span :class="styles.cloneLabel">HTTPS</span>
							<div :class="styles.cloneField">
								<code :class="styles.url" :title="info.data.value.clone_url">{{ info.data.value.clone_url }}</code>
								<CopyButton :text="info.data.value.clone_url" label="Copy the clone URL" icon-only />
							</div>
							<p :class="styles.cloneHint">Clone with <code>jj git clone</code> or <code>git clone</code>.</p>
						</div>
					</Popover>
					<Popover v-if="!project && hasRight('admin') && !settings.sandbox" v-model:open="githubOpen" title="Import from GitHub" align="end" width="20rem">
						<template #trigger>
							<Button size="sm" icon="download" icon-end="chevron-down" data-testid="github-imports">GitHub</Button>
						</template>
						<div :class="styles.cloneBody">
							<Button size="sm" :to="{ name: 'import', query: { refresh: joinPath(props.org, props.repo) } }" data-testid="refresh-main">Refresh main</Button>
							<p :class="styles.cloneHint">Compare branch tips before updating this repository.</p>
							<Button v-if="runsIssues" size="sm" :to="{ name: 'import', query: { issues: joinPath(props.org, props.repo) } }" data-testid="import-issues">Import issues</Button>
						</div>
					</Popover>
					<Button
						v-if="project && runsIssues && hasRight('admin') && !settings.sandbox"
						size="sm"
						icon="download"
						:to="{ name: 'import', query: { issues: joinPath(props.org, props.repo), project } }"
						data-testid="import-issues"
					>Import issues</Button>
					<DeleteNodeDialog v-if="info.data.value && hasRight('admin')" v-model:open="deleting" :path="joinPath(props.org, props.repo)" kind="repo">
						<template #trigger>
							<Button size="sm" variant="danger" icon="trash" data-testid="delete-repo">Delete</Button>
						</template>
					</DeleteNodeDialog>
				</div>
			</div>
			<div :class="styles.tabRow">
				<nav ref="tabNav" :class="[tabStyles.list, styles.tabs]" aria-label="Repository">
					<RouterLink
						:to="focused && project ? projectLocation(props.org, props.repo, project) : repoLocation(props.org, props.repo)"
						:class="tabStyles.tab"
						:aria-current="onOverview ? 'page' : undefined"
					>
						<Icon :name="focused && !project ? 'folder' : 'repo'" :size="15" :class="styles.tabIcon" /> {{ focused && !project ? "Projects" : "Overview" }}
					</RouterLink>
					<RouterLink
						:to="codeLocation"
						:class="tabStyles.tab"
						:aria-current="route.name === 'code-tree' || route.name === 'code-blob' || route.name === 'code-search' ? 'page' : undefined"
					>
						<Icon name="code" :size="15" :class="styles.tabIcon" /> Code
					</RouterLink>
					<template v-if="!(focused && project)">
					<RouterLink
						:to="{ name: 'changes', params: { ...repoParams(props.org, props.repo) } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'changes' || route.name === 'change' || route.name === 'commit-signature' ? 'page' : undefined"
					>
						<Icon name="history" :size="15" :class="styles.tabIcon" /> Changes
					</RouterLink>
					<RouterLink
						:to="{ name: 'pulls', params: { ...repoParams(props.org, props.repo) } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'pulls' || route.name === 'pull' ? 'page' : undefined"
					>
						<Icon name="pull" :size="15" :class="styles.tabIcon" /> Pull requests
					</RouterLink>
					<RouterLink
						:to="{ name: 'activity', params: { ...repoParams(props.org, props.repo) } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'activity' ? 'page' : undefined"
					>
						<Icon name="inbox" :size="15" :class="styles.tabIcon" /> Activity
					</RouterLink>
					</template>
					<RouterLink
						v-for="tab in tabs"
						:key="`${tab.scope}/${tab.extension}/${tab.id}`"
						:to="tabPath(tab)"
						:class="tabStyles.tab"
						:aria-current="active(tab) ? 'page' : undefined"
					>
						<Icon :name="iconFor(tab.icon)" :size="15" :class="styles.tabIcon" /> {{ tab.title ?? tab.extensionName }}
						<span v-if="tab.badge !== undefined && tab.badge !== null" :class="styles.count" data-numeric>{{ tab.badge }}</span>
					</RouterLink>
					<template v-if="!(focused && project) && hasRight('admin')">
					<RouterLink
						:to="{ name: 'repo-settings', params: { ...repoParams(props.org, props.repo) } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'repo-settings' ? 'page' : undefined"
					>
						<Icon name="settings" :size="15" :class="styles.tabIcon" /> Settings
					</RouterLink>
					</template>
				</nav>
				<div :class="styles.commands"><CommandMenu :org="props.org" :repo="scope" /></div>
			</div>
		</header>
		<template v-if="props.overview">
			<ProblemAlert v-if="projects.error.value" title="Couldn’t load projects" :error="projects.error.value" compact @retry="projects.reload()" />
			<ProjectMap v-else :org="props.org" :repo="props.repo" :projects="projects.data.value"
				:refs="refs" :config="config" @refresh="refreshExtensions" />
			<ProjectIndex v-if="focused" :org="props.org" :repo="props.repo" :projects="projectList" />
			<RepoOverview v-else :config="config" :refs="refs" />
		</template>
		<RouterView v-else />
		<PageDialog />
	</template>
</template>
