<script setup lang="ts">
/**
 * A group: its subgroups and repositories, and, for owners, creating either. With `settings`,
 * renaming, moving and deleting it instead.
 */
import { computed, defineAsyncComponent, onBeforeUnmount, onMounted, ref } from "vue";
import { RouterLink, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { tabs as tabsRecipe } from "styled-system/recipes";
import Alert from "../components/ds/Alert.vue";
import Avatar from "../components/ds/Avatar.vue";
import Badge from "../components/ds/Badge.vue";
import Button from "../components/ds/Button.vue";
import CreateSlugForm from "../components/CreateSlugForm.vue";
import CopyButton from "../components/ui/CopyButton.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import { hasRight } from "../lib/account.ts";
import { client } from "../lib/client.ts";
import { nodeLocation, repoParams, splitPath } from "../lib/paths.ts";
import { treeNav } from "../lib/tree-nav.ts";
import { notify } from "../lib/toast.ts";
import type { TreeNode } from "../lib/types.ts";

const NodeSettings = defineAsyncComponent(() => import("../components/settings/NodeSettings.vue"));
const props = defineProps<{ path: string; node: Extract<TreeNode, { kind: "group" }>; settings?: boolean }>();
const emit = defineEmits<{ changed: [] }>();
const router = useRouter();

const children = computed(() => props.node.children ?? []);
const creating = ref<"group" | "repo" | null>(null);
const toggle = (kind: "group" | "repo") => (creating.value = creating.value === kind ? null : kind);

const create = async (slug: string) => {
	const kind = creating.value ?? "repo";
	const made = await client.createChild(props.path, kind, slug);
	notify(`Created ${made.path}`, "success");
	treeNav.invalidate(props.path);
	emit("changed");
	await router.push(nodeLocation(made.path));
};

const repos = computed(() => children.value.filter((c) => c.kind === "repo").length);
// Once the group is painted, warm the shared view for its repository links.
// No repository data is requested until navigation.
let warm: number | undefined;
onMounted(() => {
	const connection = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection;
	if (repos.value && !connection?.saveData) {
		warm = window.requestIdleCallback?.(() => void import("./RepoLayout.vue").catch(() => {}));
	}
});
onBeforeUnmount(() => {
	if (warm !== undefined) window.cancelIdleCallback(warm);
});

const groups = computed(() => children.value.length - repos.value);
const summary = computed(() =>
	[
		groups.value ? `${groups.value} ${groups.value === 1 ? "group" : "groups"}` : null,
		repos.value ? `${repos.value} ${repos.value === 1 ? "repository" : "repositories"}` : null,
	].filter(Boolean).join(", "),
);

/** The settings of this group; a group is addressed like a repository there. */
const settingsLocation = computed(() => {
	const { org, repo } = splitPath(props.path);
	return { name: "repo-settings", params: repoParams(org, repo) };
});

const tabStyles = tabsRecipe();
const styles = {
	list: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		overflow: "hidden",
	}),
	listHead: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "space-between",
		gap: "3",
		px: { base: "4", md: "5" },
		h: "10",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		bg: "bg.subtle",
		fontSize: "sm",
		color: "fg.muted",
		fontWeight: "medium",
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
		flexWrap: { base: "nowrap", sm: "wrap", md: "nowrap" },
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
		// The whole row opens the node; the copy button sits above this.
		_after: { content: '""', position: "absolute", inset: 0 },
		_hover: { textDecoration: "underline" },
	}),
	kind: css({ color: "fg.muted", fontSize: "sm" }),
	end: css({ display: "flex", alignItems: "center", gap: "3", minW: 0, maxW: "full", flex: { base: "0 0 auto", sm: "1 1 100%", md: "0 1 auto" }, pl: { sm: "11", md: "0" } }),
	clone: css({
		position: "relative",
		zIndex: 1,
		display: { base: "none", sm: "flex" },
		alignItems: "center",
		gap: "1",
		minW: 0,
		ml: { md: "auto" },
	}),
	url: css({
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.muted",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.subtle",
		px: "2",
		py: "0.5",
		borderRadius: "md",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		maxW: "22rem",
	}),
	chevron: css({ color: "fg.subtle", flexShrink: 0, display: { base: "none", md: "block" } }),
	tabs: css({ mb: "6" }),
	create: css({ mb: "6", maxW: "2xl" }),
	eyebrow: css({ display: "flex", gap: "2", alignItems: "center", mb: "0.5", color: "fg.muted", fontSize: "sm" }),
};
</script>

<template>
	<PageHeader :title="props.node.slug" :description="`Groups and repositories in ${props.path}.`">
		<template #leading>
			<Avatar :name="props.node.slug" shape="square" size="xl" />
		</template>
		<template #eyebrow>
			<div :class="styles.eyebrow">
				<Icon name="org" :size="14" /> Group
				<Badge v-if="props.node.hosted_in" tone="neutral">pool {{ props.node.hosted_in }}</Badge>
			</div>
		</template>
		<template v-if="hasRight('admin') && !props.settings" #actions>
			<Button icon="org" :aria-expanded="creating === 'group'" @click="toggle('group')">New group</Button>
			<Button icon="download" :to="{ name: 'import', query: { into: props.path } }">Import from GitHub</Button>
			<Button variant="solid" icon="plus" :aria-expanded="creating === 'repo'" @click="toggle('repo')">New repository</Button>
		</template>
	</PageHeader>

	<nav v-if="hasRight('admin')" :class="[tabStyles.list, styles.tabs]" aria-label="Group">
		<RouterLink :to="nodeLocation(props.path)" :class="tabStyles.tab" :aria-current="props.settings ? undefined : 'page'">
			<Icon name="org" :size="15" /> Overview
		</RouterLink>
		<RouterLink :to="settingsLocation" :class="tabStyles.tab" :aria-current="props.settings ? 'page' : undefined">
			<Icon name="settings" :size="15" /> Settings
		</RouterLink>
	</nav>

	<template v-if="props.settings">
		<NodeSettings v-if="hasRight('admin')" :path="props.path" kind="group" :id="props.node.id" :empty="children.length === 0" />
		<Alert v-else tone="info" title="Group settings are for owners only">
			Renaming, moving and deleting a group is restricted to forge owners.
		</Alert>
	</template>
	<template v-else>

	<div v-if="creating && hasRight('admin')" :class="styles.create">
		<CreateSlugForm
			:key="creating"
			:label="creating === 'group' ? 'Group name' : 'Repository name'"
			:placeholder="creating === 'group' ? 'platform' : 'api'"
			:submit="creating === 'group' ? 'Create group' : 'Create repository'"
			:prefix="`${props.path}/`"
			:create="create"
			@cancel="creating = null"
		/>
	</div>

	<EmptyState
		v-if="children.length === 0"
		icon="org"
		title="Nothing here yet"
		description="A group holds repositories and other groups. A repository's committed tartan.cue decides which extensions it runs."
	>
		<Button v-if="hasRight('admin')" variant="solid" icon="plus" @click="creating = 'repo'">Create a repository</Button>
	</EmptyState>
	<div v-else :class="styles.list">
		<div :class="styles.listHead">
			<span>{{ summary }}</span>
			<span v-if="props.node.open_issues !== undefined">{{ props.node.open_issues }} open {{ props.node.open_issues === 1 ? "issue" : "issues" }} in all</span>
		</div>
		<ul :class="styles.rows" role="list" data-testid="group-children">
			<li v-for="child in children" :key="child.path" :class="styles.row">
				<Avatar :name="child.slug" :src="child.image" shape="square" size="md" />
				<div :class="styles.main">
					<RouterLink :to="nodeLocation(child.path)" :class="styles.link">{{ child.slug }}</RouterLink>
					<span :class="styles.kind">{{ child.kind === "group" ? "Group" : "Repository" }}</span>
				</div>
				<div :class="styles.end">
					<div v-if="child.clone_url" :class="styles.clone">
						<code :class="styles.url" :title="child.clone_url">{{ child.clone_url }}</code>
						<CopyButton :text="child.clone_url" :label="`Copy the clone URL of ${child.path}`" />
					</div>
					<Badge
						v-if="child.open_issues !== undefined"
						:tone="child.open_issues > 0 ? 'accent' : 'muted'"
						:data-testid="`open-issues-${child.path}`"
					>{{ child.open_issues }} open {{ child.open_issues === 1 ? "issue" : "issues" }}</Badge>
					<Icon name="chevron-right" :class="styles.chevron" />
				</div>
			</li>
		</ul>
	</div>
	</template>
</template>
