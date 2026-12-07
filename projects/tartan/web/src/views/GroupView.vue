<script setup lang="ts">
/** A group: its subgroups and repositories, and, for owners, creating either. */
import { computed, ref } from "vue";
import { RouterLink, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { badge, button } from "styled-system/recipes";
import CreateSlugForm from "../components/CreateSlugForm.vue";
import CopyButton from "../components/ui/CopyButton.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import { hasRight } from "../lib/account.ts";
import { client } from "../lib/client.ts";
import { nodeLocation } from "../lib/paths.ts";
import { treeNav } from "../lib/tree-nav.ts";
import { notify } from "../lib/toast.ts";
import type { TreeNode } from "../lib/types.ts";

const props = defineProps<{ path: string; node: Extract<TreeNode, { kind: "group" }> }>();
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

const styles = {
	list: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
		"& > li + li": { borderTopWidth: "1px", borderColor: "border.default" },
	}),
	row: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		px: "4",
		py: "3",
		flexWrap: { base: "wrap", md: "nowrap" },
		_hover: { bg: "bg.subtle" },
	}),
	link: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		fontWeight: "semibold",
		color: "fg.default",
		borderRadius: "sm",
		_hover: { color: "accent.fg", textDecoration: "underline" },
		focusRing: "outside",
	}),
	icon: css({ color: "fg.subtle" }),
	kind: css({ color: "fg.muted", fontSize: "sm" }),
	clone: css({ ml: { md: "auto" }, display: "flex", alignItems: "center", gap: "1", minW: 0, maxW: "full" }),
	url: css({
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.muted",
		bg: "bg.subtle",
		px: "2",
		py: "1",
		borderRadius: "md",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
	}),
	create: css({ mb: "6" }),
	eyebrow: css({ display: "flex", gap: "2", alignItems: "center", mb: "2", color: "fg.muted", fontSize: "sm" }),
	actions: css({ display: "flex", gap: "2", flexWrap: "wrap" }),
};
</script>

<template>
	<PageHeader :title="props.node.slug" :description="`Groups and repositories in ${props.path}.`">
		<template #eyebrow>
			<div :class="styles.eyebrow">
				<Icon name="org" :size="14" /> Group
				<span v-if="props.node.hosted_in" :class="badge()">pool {{ props.node.hosted_in }}</span>
			</div>
		</template>
		<template v-if="hasRight('admin')" #actions>
			<div :class="styles.actions">
				<button type="button" :class="button({ variant: 'outline' })" :aria-expanded="creating === 'group'" @click="toggle('group')">
					<Icon name="org" /> New group
				</button>
				<button type="button" :class="button({ variant: 'solid' })" :aria-expanded="creating === 'repo'" @click="toggle('repo')">
					<Icon name="plus" /> New repository
				</button>
			</div>
		</template>
	</PageHeader>

	<div v-if="creating && hasRight('admin')" :class="styles.create">
		<CreateSlugForm
			:key="creating"
			:label="creating === 'group' ? 'Group name' : 'Repository name'"
			:placeholder="creating === 'group' ? 'platform' : 'api'"
			:submit="creating === 'group' ? 'Create group' : 'Create repository'"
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
		<button v-if="hasRight('admin')" type="button" :class="button({ variant: 'solid' })" @click="creating = 'repo'">
			<Icon name="plus" /> Create a repository
		</button>
	</EmptyState>
	<ul v-else :class="styles.list" role="list" data-testid="group-children">
		<li v-for="child in children" :key="child.path" :class="styles.row">
			<RouterLink :to="nodeLocation(child.path)" :class="styles.link">
				<Icon :name="child.kind === 'group' ? 'org' : 'repo'" :class="styles.icon" /> {{ child.slug }}
			</RouterLink>
			<span :class="styles.kind">{{ child.kind === "group" ? "Group" : "Repository" }}</span>
			<span
				v-if="child.open_issues !== undefined"
				:class="badge({ tone: child.open_issues > 0 ? 'accent' : 'muted' })"
				:data-testid="`open-issues-${child.path}`"
			>{{ child.open_issues }} open {{ child.open_issues === 1 ? "issue" : "issues" }}</span>
			<div v-if="child.clone_url" :class="styles.clone">
				<code :class="styles.url" :title="child.clone_url">{{ child.clone_url }}</code>
				<CopyButton :text="child.clone_url" :label="`Copy the clone URL of ${child.path}`" />
			</div>
		</li>
	</ul>
</template>
