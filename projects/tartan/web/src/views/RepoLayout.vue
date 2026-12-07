<script setup lang="ts">
/** A repository: its header and tabs, and the identity and extensions its pages share. */
import { computed, provide, watch } from "vue";
import { RouterLink, RouterView, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { badge, tabs as tabsRecipe } from "styled-system/recipes";
import CopyButton from "../components/ui/CopyButton.vue";
import Icon from "../components/ui/Icon.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import CommandMenu from "../components/ext/CommandMenu.vue";
import PageDialog from "../components/ext/PageDialog.vue";
import RepoOverview from "./RepoOverview.vue";
import { isNotFound } from "../lib/api.ts";
import { client, registry } from "../lib/client.ts";
import { basePath, type Contribution, pagePath, resolveAlias, tabs as tabsOf } from "../lib/contributions.ts";
import { iconFor } from "../lib/icons.ts";
import { repoContextKey } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { settings } from "../lib/settings.ts";
import { ancestry, joinPath, nodeLocation, repoLocation, repoParams } from "../lib/paths.ts";

/** `overview`: show the repository's overview (its path's own page) instead of a routed page. */
const props = defineProps<{ org: string; repo: string; overview?: boolean }>();
const route = useRoute();

const org = computed(() => props.org);
const repo = computed(() => props.repo);
const sources = [() => props.org, () => props.repo, () => settings.sandbox];
const info = useResource((signal) => client.getRepo(props.org, props.repo, signal), sources);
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

const tabStyles = tabsRecipe();
const styles = {
	head: css({ mb: "6", display: "grid", gridTemplateColumns: "minmax(0, 1fr)", gap: "3" }),
	titleRow: css({ display: "flex", alignItems: "center", gap: "3", flexWrap: "wrap" }),
	title: css({ fontSize: { base: "2xl", md: "3xl" }, minW: 0, overflowWrap: "anywhere", fontWeight: "semibold", letterSpacing: "-0.02em", display: "flex", gap: "1", alignItems: "baseline" }),
	orgPart: css({ color: "fg.muted", fontWeight: "normal", _hover: { color: "accent.fg" } }),
	clone: css({ display: "flex", alignItems: "center", gap: "1", minW: 0, maxW: "full", flex: { base: "1 1 100%", md: "0 1 auto" } }),
	tabRow: css({ display: "flex", alignItems: "center", gap: "2", boxShadow: "inset 0 -1px 0 token(colors.border.default)" }),
	tabs: css({ flex: 1, minW: 0, boxShadow: "none !important" }),
	count: css({
		minW: "5",
		h: "5",
		px: "1.5",
		display: "inline-grid",
		placeItems: "center",
		borderRadius: "full",
		bg: "bg.subtle",
		color: "fg.muted",
		fontSize: "xs",
		fontWeight: "medium",
		fontVariantNumeric: "tabular-nums",
	}),
	url: css({
		fontFamily: "mono",
		fontSize: "sm",
		minW: 0,
		color: "fg.muted",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		px: "2",
		py: "1",
		borderRadius: "md",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
	}),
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
		<div :class="styles.head">
			<div :class="styles.titleRow">
				<h1 :class="styles.title">
					<template v-for="group in ancestry(props.org)" :key="group.path">
						<RouterLink :to="nodeLocation(group.path)" :class="styles.orgPart">{{ group.slug }}</RouterLink>
						<span :class="styles.orgPart" aria-hidden="true">/</span>
					</template>
					<span>{{ props.repo }}</span>
				</h1>
				<span v-if="info.data.value?.hosted_in" :class="badge()">pool {{ info.data.value.hosted_in }}</span>
				<div v-if="info.data.value" :class="styles.clone">
					<code :class="styles.url" :title="info.data.value.clone_url">{{ info.data.value.clone_url }}</code>
					<CopyButton :text="info.data.value.clone_url" label="Copy the clone URL" />
				</div>
			</div>
			<div :class="styles.tabRow">
			<nav :class="[tabStyles.list, styles.tabs]" aria-label="Repository">
				<RouterLink
					:to="repoLocation(props.org, props.repo)"
					:class="tabStyles.tab"
					:aria-current="props.overview ? 'page' : undefined"
				>
					<Icon name="repo" :size="15" /> Overview
				</RouterLink>
				<RouterLink
					:to="{ name: 'code-tree', params: { ...repoParams(props.org, props.repo), rest: [] } }"
					:class="tabStyles.tab"
					:aria-current="route.name === 'code-tree' || route.name === 'code-blob' || route.name === 'code-search' ? 'page' : undefined"
				>
					<Icon name="code" :size="15" /> Code
				</RouterLink>
				<RouterLink
					:to="{ name: 'changes', params: { ...repoParams(props.org, props.repo) } }"
					:class="tabStyles.tab"
					:aria-current="route.name === 'changes' || route.name === 'change' ? 'page' : undefined"
				>
					<Icon name="history" :size="15" /> Changes
				</RouterLink>
				<RouterLink
					:to="{ name: 'activity', params: { ...repoParams(props.org, props.repo) } }"
					:class="tabStyles.tab"
					:aria-current="route.name === 'activity' ? 'page' : undefined"
				>
					<Icon name="inbox" :size="15" /> Activity
				</RouterLink>
				<RouterLink
					v-for="tab in tabs"
					:key="`${tab.extension}/${tab.id}`"
					:to="tabPath(tab)"
					:class="tabStyles.tab"
					:aria-current="active(tab) ? 'page' : undefined"
				>
					<Icon :name="iconFor(tab.icon)" :size="15" /> {{ tab.title ?? tab.extensionName }}
					<span v-if="tab.badge !== undefined && tab.badge !== null" :class="styles.count" data-numeric>{{ tab.badge }}</span>
				</RouterLink>
			</nav>
			<CommandMenu :org="props.org" :repo="props.repo" />
			</div>
		</div>
		<RepoOverview v-if="props.overview" />
		<RouterView v-else />
		<PageDialog />
	</template>
</template>
