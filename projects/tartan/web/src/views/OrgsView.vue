<script setup lang="ts">
/** The top of the forge's tree: its top-level groups and repositories, and creating either. */
import { ref } from "vue";
import { RouterLink, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { card, stepNumber } from "styled-system/recipes";
import { Avatar, Button } from "../components/ds";
import CreateSlugForm from "../components/CreateSlugForm.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { client } from "../lib/client.ts";
import { useResource } from "../lib/resource.ts";
import { hasRight } from "../lib/account.ts";
import { settings } from "../lib/settings.ts";
import { notify } from "../lib/toast.ts";
import { nodeLocation } from "../lib/paths.ts";
import { treeNav } from "../lib/tree-nav.ts";

const router = useRouter();
const orgs = useResource((signal) => client.children("", signal), [() => settings.sandbox]);
const creating = ref<"group" | "repo" | null>(null);
const toggle = (kind: "group" | "repo") => (creating.value = creating.value === kind ? null : kind);

const create = async (slug: string) => {
	const kind = creating.value ?? "group";
	const made = await client.createChild("", kind, slug);
	notify(`Created ${kind === "group" ? "group" : "repository"} ${made.path}`, "success");
	treeNav.invalidate("");
	await router.push(nodeLocation(made.path));
};

const cardStyles = card();
const styles = {
	grid: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", sm: "repeat(2, minmax(0, 1fr))", xl: "repeat(3, minmax(0, 1fr))", "2xl": "repeat(4, minmax(0, 1fr))" },
		gap: "3",
	}),
	tile: css({
		display: "flex",
		alignItems: "center",
		gap: "3.5",
		h: "full",
		px: "4",
		py: "4",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		transitionProperty: "border-color, box-shadow, transform",
		transitionDuration: "fast",
		transitionTimingFunction: "default",
		_hover: { borderColor: "border.strong", boxShadow: "sm", "& [data-chevron]": { color: "fg.default", transform: "translateX(2px)" } },
		focusRing: "outside",
	}),
	text: css({ display: "grid", gap: "0.5", minW: 0, flex: 1 }),
	name: css({ fontWeight: "semibold", fontSize: "lg", color: "fg.default", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	sub: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "center",
		columnGap: "1.5",
		color: "fg.muted",
		fontSize: "sm",
		"& > * + *::before": { content: '"·"', mr: "1.5", color: "fg.subtle" },
	}),
	chevron: css({ color: "fg.subtle", flexShrink: 0, transitionProperty: "transform, color", transitionDuration: "fast" }),
	create: css({ mb: "6", maxW: "2xl" }),
	section: css({ display: "flex", alignItems: "center", gap: "2", mb: "3", fontSize: "sm", fontWeight: "medium", color: "fg.muted" }),
	intro: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "3fr 2fr" },
		gap: "4",
		alignItems: "stretch",
	}),
	steps: css({
		display: "grid",
		gap: "4",
		"& li": { display: "flex", gap: "3", color: "fg.muted", fontSize: "md" },
		"& b": { color: "fg.default", fontWeight: "medium" },
		"& code": { fontSize: "sm" },
	}),
};
</script>

<template>
	<PageHeader
		title="Groups and repositories"
		description="The top of the forge's tree: groups hold repositories and other groups. Repositories configure their own extensions in committed CUE."
	>
		<template #actions>
			<template v-if="hasRight('admin')">
				<Button icon="org" :aria-expanded="creating === 'group'" @click="toggle('group')">New group</Button>
				<Button icon="download" :to="{ name: 'import' }">Import from GitHub</Button>
				<Button variant="solid" icon="plus" :aria-expanded="creating === 'repo'" @click="toggle('repo')">
					New repository
				</Button>
			</template>
		</template>
	</PageHeader>

	<div v-if="creating && hasRight('admin')" :class="styles.create">
		<CreateSlugForm
			:key="creating"
			:label="creating === 'group' ? 'Group name' : 'Repository name'"
			:placeholder="creating === 'group' ? 'acme' : 'handbook'"
			:submit="creating === 'group' ? 'Create group' : 'Create repository'"
			:create="create"
			@cancel="creating = null"
		/>
	</div>

	<ProblemAlert v-if="orgs.error.value" :error="orgs.error.value" @retry="orgs.reload()" />
	<Skeleton v-else-if="orgs.loading.value && !orgs.data.value" :rows="3" variant="tiles" />
	<template v-else-if="orgs.data.value">
		<div v-if="orgs.data.value.length === 0" :class="styles.intro">
			<EmptyState
				icon="org"
				title="Nothing here yet"
				description="Create a repository, at the top level or in a group, then push a tartan.cue that installs Issues and Kanban."
			>
				<Button v-if="hasRight('admin')" variant="solid" icon="plus" @click="creating = 'repo'">Create your first repository</Button>
			</EmptyState>
			<section :class="cardStyles.root" aria-labelledby="how-title">
				<div :class="cardStyles.header"><h2 id="how-title" :class="cardStyles.title">How it fits together</h2></div>
				<ol :class="[cardStyles.body, styles.steps]">
					<li><span :class="stepNumber()">1</span><span><b>Create a repository</b>, here or in a group.</span></li>
					<li><span :class="stepNumber()">2</span><span><b>Push a <code>tartan.cue</code></b> that imports the extension modules this forge serves.</span></li>
					<li><span :class="stepNumber()">3</span><span><b>Use the extensions</b>: file issues with typed properties and drag them across boards.</span></li>
				</ol>
			</section>
		</div>
		<template v-else>
			<div :class="styles.section">
				{{ orgs.data.value.length === 1 ? "1 item" : `${orgs.data.value.length} items` }}
			</div>
			<ul :class="styles.grid" role="list">
				<li v-for="org in orgs.data.value" :key="org.path">
					<RouterLink :to="nodeLocation(org.path)" :class="styles.tile">
						<Avatar :name="org.slug" shape="square" size="lg" />
						<span :class="styles.text">
							<span :class="styles.name">{{ org.slug }}</span>
							<span :class="styles.sub">
								<span>{{ org.kind === "group" ? "Group" : "Repository" }}</span>
								<span v-if="org.open_issues !== undefined">
									{{ org.open_issues }} open {{ org.open_issues === 1 ? "issue" : "issues" }}
								</span>
							</span>
						</span>
						<Icon name="chevron-right" :class="styles.chevron" data-chevron />
					</RouterLink>
				</li>
			</ul>
		</template>
	</template>
</template>
