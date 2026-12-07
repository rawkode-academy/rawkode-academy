<script setup lang="ts">
/** The top of the forge's tree: its top-level groups and repositories, and creating a group. */
import { ref } from "vue";
import { RouterLink, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { avatar, button, card, stepNumber } from "styled-system/recipes";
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
const creating = ref(false);

const create = async (slug: string) => {
	const org = await client.createOrg(slug);
	notify(`Created group ${org.slug}`, "success");
	treeNav.invalidate("");
	await router.push(nodeLocation(org.slug));
};

const cardStyles = card();
const styles = {
	grid: css({
		display: "grid",
		gridTemplateColumns: { base: "1fr", sm: "repeat(2, 1fr)", lg: "repeat(3, 1fr)" },
		gap: "3",
	}),
	tile: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		p: "4",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		boxShadow: "xs",
		transitionProperty: "border-color, background-color",
		transitionDuration: "fast",
		transitionTimingFunction: "default",
		_hover: { borderColor: "border.strong", bg: "bg.subtle" },
		focusRing: "outside",
	}),
	name: css({ fontWeight: "semibold", fontSize: "lg" }),
	sub: css({ color: "fg.muted", fontSize: "sm" }),
	chevron: css({ ml: "auto", color: "fg.subtle" }),
	create: css({ mb: "6" }),
	intro: css({
		display: "grid",
		gridTemplateColumns: { base: "1fr", md: "2fr 1fr" },
		gap: "4",
		mb: "8",
	}),
	steps: css({
		display: "grid",
		gap: "3",
		counterReset: "step",
		"& li": { display: "flex", gap: "3", color: "fg.muted" },
		"& b": { color: "fg.default", fontWeight: "medium" },
	}),
};
</script>

<template>
	<PageHeader
		title="Groups and repositories"
		description="The top of the forge's tree: groups hold repositories and other groups. Repositories configure their own extensions in committed CUE."
	>
		<template #actions>
			<button
				v-if="hasRight('admin')"
				type="button"
				:class="button({ variant: 'solid' })"
				:aria-expanded="creating"
				@click="creating = !creating"
			>
				<Icon name="plus" /> New group
			</button>
		</template>
	</PageHeader>

	<div v-if="creating && hasRight('admin')" :class="styles.create">
		<CreateSlugForm
			label="Group name"
			placeholder="acme"
			submit="Create group"
			:create="create"
			@cancel="creating = false"
		/>
	</div>

	<ProblemAlert v-if="orgs.error.value" :error="orgs.error.value" @retry="orgs.reload()" />
	<Skeleton v-else-if="orgs.loading.value && !orgs.data.value" :rows="3" variant="tiles" />
	<template v-else-if="orgs.data.value">
		<div v-if="orgs.data.value.length === 0" :class="styles.intro">
			<EmptyState
				icon="org"
				title="Nothing here yet"
				description="Create a group, add a repository to it, then push a tartan.cue that installs Issues and Kanban."
			>
				<button v-if="hasRight('admin')" type="button" :class="button({ variant: 'solid' })" @click="creating = true">
					<Icon name="plus" /> Create your first group
				</button>
			</EmptyState>
			<section :class="cardStyles.root" aria-labelledby="how-title">
				<div :class="cardStyles.header"><h2 id="how-title" :class="cardStyles.title">How it fits together</h2></div>
				<ol :class="[cardStyles.body, styles.steps]">
					<li><span :class="stepNumber()">1</span><span><b>Create a group</b> and a repository in it.</span></li>
					<li><span :class="stepNumber()">2</span><span><b>Push a <code>tartan.cue</code></b> that imports the extension modules this forge serves.</span></li>
					<li><span :class="stepNumber()">3</span><span><b>Use the extensions</b>: file issues with typed properties and drag them across boards.</span></li>
				</ol>
			</section>
		</div>
		<ul v-else :class="styles.grid" role="list">
			<li v-for="org in orgs.data.value" :key="org.path">
				<RouterLink :to="nodeLocation(org.path)" :class="styles.tile">
					<span :class="avatar({ shape: 'square', size: 'lg' })" aria-hidden="true">{{ org.slug.slice(0, 2) }}</span>
					<span>
						<span :class="styles.name">{{ org.slug }}</span>
						<br />
						<span :class="styles.sub">{{ org.kind === "group" ? "Group" : "Repository" }}</span>
					</span>
					<Icon name="chevron-right" :class="styles.chevron" />
				</RouterLink>
			</li>
		</ul>
	</template>
</template>
