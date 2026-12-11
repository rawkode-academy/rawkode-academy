<script setup lang="ts">
/** A repository: its header and tabs, and the identity and extensions its pages share. */
import { computed, nextTick, provide, ref, watch } from "vue";
import { RouterLink, RouterView, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { tabs as tabsRecipe } from "styled-system/recipes";
import { Badge, Button, Popover } from "../components/ds/index.ts";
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
import type { RepoView } from "../lib/types.ts";
import { settings } from "../lib/settings.ts";
import { ancestry, joinPath, nodeLocation, repoLocation, repoParams } from "../lib/paths.ts";

/** `overview`: show the repository's overview (its path's own page) instead of a routed page. */
const props = defineProps<{ org: string; repo: string; overview?: boolean; resolved?: RepoView }>();
const route = useRoute();

const org = computed(() => props.org);
const repo = computed(() => props.repo);
const sources = [() => props.org, () => props.repo, () => settings.sandbox];
// The canonical overview has already fetched this exact tree endpoint and checked access.
const info = useResource(async (signal) => props.resolved ?? client.getRepo(props.org, props.repo, signal),
	[...sources, () => props.resolved]);
const extensions = useResource(
	(signal) => client.listExtensions(props.org, props.repo, signal),
	sources,
);
// The contributions: listed once per repository, and again when stale.
watch(sources, () => void registry.ensure(props.org, props.repo), { immediate: true });
const contributions = computed(() => registry.get(props.org, props.repo));
const refreshExtensions = () => {
	void extensions.reload();
	void registry.refresh(props.org, props.repo);
};

provide(repoContextKey, { org, repo, info, extensions, contributions, refreshExtensions });

/** The extension the current page belongs to, if any. */
const currentExtension = computed(() => {
	if (typeof route.params.ext === "string") return route.params.ext;
	return typeof route.params.alias === "string" ? resolveAlias(contributions.value, route.params.alias) : null;
});
const tabs = computed(() => tabsOf(contributions.value));
const tabPath = (tab: Contribution) => pagePath(basePath(contributions.value, props.org, props.repo, tab.extension), tab);
const active = (tab: Contribution) => currentExtension.value === tab.extension;

/** On a narrow screen the tabs scroll: keep the current one in view. */
const tabNav = ref<HTMLElement>();
watch(
	() => route.fullPath,
	() => void nextTick(() => tabNav.value?.querySelector("[aria-current=page]")?.scrollIntoView?.({ block: "nearest", inline: "nearest" })),
	{ flush: "post" },
);

const tabStyles = tabsRecipe();
const cloneOpen = ref(false);
const deleting = ref(false);
/** Issues can be imported only into a repository that runs Issues. */
const runsIssues = computed(() => (extensions.data.value ?? []).some((i) => i.extension_id === "issues.tartan.rawkode.academy"));
const styles = {
	head: css({ mb: { base: "5", md: "6" }, display: "grid", gridTemplateColumns: "minmax(0, 1fr)", gap: { base: "3", md: "4" } }),
	titleRow: css({ display: "flex", alignItems: "center", gap: "3", minW: 0 }),
	mark: css({
		display: "grid",
		placeItems: "center",
		flexShrink: 0,
		w: "9",
		h: "9",
		borderRadius: "lg",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		color: "fg.muted",
		boxShadow: "xs",
	}),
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
	actions: css({ ml: "auto", display: "flex", alignItems: "center", gap: "2", flexShrink: 0 }),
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
		alignItems: "center",
		gap: "2",
		minW: 0,
		boxShadow: "inset 0 -1px 0 token(colors.border.default)",
	}),
	tabs: css({ flex: 1, minW: 0, boxShadow: "none !important" }),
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
	commands: css({ flexShrink: 0 }),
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
	<template v-else>
		<header :class="styles.head">
			<div :class="styles.titleRow">
				<Avatar :name="joinPath(props.org, props.repo)" shape="square" size="lg" />
				<h1 :class="styles.title">
					<template v-for="group in ancestry(props.org)" :key="group.path">
						<RouterLink :to="nodeLocation(group.path)" :class="styles.orgPart">{{ group.slug }}</RouterLink>
						<span :class="styles.slash" aria-hidden="true">/</span>
					</template>
					<span>{{ props.repo }}</span>
				</h1>
				<Badge v-if="info.data.value?.hosted_in" :class="styles.pool" tone="neutral">pool {{ info.data.value.hosted_in }}</Badge>
				<div :class="styles.actions">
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
					<Button
						v-if="runsIssues && hasRight('admin')"
						size="sm"
						variant="outline"
						icon="download"
						:to="{ name: 'import', query: { issues: joinPath(props.org, props.repo) } }"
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
						:to="repoLocation(props.org, props.repo)"
						:class="tabStyles.tab"
						:aria-current="props.overview ? 'page' : undefined"
					>
						<Icon name="repo" :size="15" :class="styles.tabIcon" /> Overview
					</RouterLink>
					<RouterLink
						:to="{ name: 'code-tree', params: { ...repoParams(props.org, props.repo), rest: [] } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'code-tree' || route.name === 'code-blob' || route.name === 'code-search' ? 'page' : undefined"
					>
						<Icon name="code" :size="15" :class="styles.tabIcon" /> Code
					</RouterLink>
					<RouterLink
						:to="{ name: 'changes', params: { ...repoParams(props.org, props.repo) } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'changes' || route.name === 'change' || route.name === 'commit-signature' ? 'page' : undefined"
					>
						<Icon name="history" :size="15" :class="styles.tabIcon" /> Changes
					</RouterLink>
					<RouterLink
						:to="{ name: 'activity', params: { ...repoParams(props.org, props.repo) } }"
						:class="tabStyles.tab"
						:aria-current="route.name === 'activity' ? 'page' : undefined"
					>
						<Icon name="inbox" :size="15" :class="styles.tabIcon" /> Activity
					</RouterLink>
					<RouterLink
						v-for="tab in tabs"
						:key="`${tab.extension}/${tab.id}`"
						:to="tabPath(tab)"
						:class="tabStyles.tab"
						:aria-current="active(tab) ? 'page' : undefined"
					>
						<Icon :name="iconFor(tab.icon)" :size="15" :class="styles.tabIcon" /> {{ tab.title ?? tab.extensionName }}
						<span v-if="tab.badge !== undefined && tab.badge !== null" :class="styles.count" data-numeric>{{ tab.badge }}</span>
					</RouterLink>
				</nav>
				<div :class="styles.commands"><CommandMenu :org="props.org" :repo="props.repo" /></div>
			</div>
		</header>
		<RepoOverview v-if="props.overview" />
		<RouterView v-else />
		<PageDialog />
	</template>
</template>
