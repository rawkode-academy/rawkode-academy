<script setup lang="ts">
/** Direct path ownership stays separate from the patch and from revision comparisons. */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { client } from "../../lib/client.ts";
import { projectLocation } from "../../lib/paths.ts";
import { shortSha } from "../../lib/code.ts";
import { useResource } from "../../lib/resource.ts";
import { Badge, Button } from "../ds/index.ts";

const props = defineProps<{ org: string; repo: string; sha: string }>();
const impact = useResource(
	(signal) => client.impact(props.org, props.repo, props.sha, signal),
	[() => props.org, () => props.repo, () => props.sha],
);
const data = computed(() => impact.data.value);
const styles = {
	row: css({ display: "flex", flexWrap: "wrap", gap: "2.5", alignItems: "center", color: "fg.muted", fontSize: "sm", my: "3" }),
	label: css({ color: "fg.default", fontWeight: "medium" }),
	project: css({ display: "inline-flex", gap: "1.5", alignItems: "center", borderRadius: "md", color: "fg.default",
		bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", py: "1", px: "2", focusRing: "outside", _hover: { bg: "bg.hover" } }),
};
</script>

<template>
	<div v-if="data && data.changedPaths" :class="styles.row" data-testid="project-impact" aria-label="Project impact">
		<span :class="styles.label">Changed paths</span>
		<RouterLink v-for="project in data.projects" :key="project.name" :class="styles.project"
			:to="projectLocation(org, repo, project.name)" :title="project.files.paths.join('\n')">
			<span v-if="project.group">{{ project.group }} /</span>
			{{ project.displayName || project.name }}
			<Badge tone="muted">{{ project.files.count }}</Badge>
		</RouterLink>
		<span v-if="data.unassigned?.count" :title="data.unassigned.paths.join('\n')">
			{{ data.unassigned.count }} outside projects
		</span>
		<span v-if="data.projectMapCommit && data.projectMapCommit !== sha">Using project map {{ shortSha(data.projectMapCommit) }}</span>
	</div>
	<div v-else-if="impact.error.value" :class="styles.row">
		Project impact unavailable
		<Button size="xs" :loading="impact.loading.value" @click="impact.reload()">Retry</Button>
	</div>
</template>
