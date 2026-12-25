<script setup lang="ts">
import WorkSide from "../components/WorkSide.vue";
/**
 * A project's overview (`/<repo>/-/p/<name>`): where it lives, what is installed on it, what
 * its installations contribute to the overview, and its README and recent changes from its
 * root path.
 */
import { projectLabel } from "../lib/projects.ts";
import { computed } from "vue";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Badge, Icon } from "../components/ds/index.ts";
import ExtSlot from "../components/ext/ExtSlot.vue";
import RepoCodeSummary from "../components/code/RepoCodeSummary.vue";
import { extensionsOf } from "../lib/contributions.ts";
import { useRepo } from "../lib/repo-context.ts";

const { org, repo, scope, project, projects, contributions } = useRepo();

const info = computed(() => projects.data.value?.find((p) => p.name === project.value));
const nameOf = (id: string) => extensionsOf(contributions.value).find((e) => e.id === id)?.name ?? id;

const cardStyles = card();
const styles = {
	page: css({ display: "grid", gap: "6" }),
	facts: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "2", px: "5", py: "4", fontSize: "sm", color: "fg.muted" }),
	root: css({ fontFamily: "mono", color: "fg.default" }),
	head: css({ display: "flex", alignItems: "center", gap: "2", "& svg": { color: "fg.muted" } }),
};
</script>

<template>
	<div v-if="info" :class="styles.page" data-testid="project-overview">
		<section :class="cardStyles.root" aria-label="Project">
			<div :class="cardStyles.header">
				<h2 :class="[cardStyles.title, styles.head]"><Icon name="folder" :size="15" /> {{ projectLabel(info) }}</h2>
			</div>
			<div :class="styles.facts">
				<span>In <code :class="styles.root">{{ info.root || "/" }}</code></span>
			</div>
		</section>
		<WorkSide title="Extensions">
			<div :class="styles.facts">
				<span v-if="info.installations.length === 0">No extensions installed</span>
				<Badge v-for="installation in info.installations" v-else :key="installation.extension_id" tone="neutral">
					{{ nameOf(installation.extension_id) }} {{ installation.version }}
				</Badge>
			</div>
		</WorkSide>
		<ExtSlot :org="org" :repo="scope" slot="repo.overview.widget" />
		<RepoCodeSummary :org="org" :repo="repo" :root="info.root" />
	</div>
</template>
