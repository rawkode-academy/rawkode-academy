<script setup lang="ts">
/** The branches (Jujutsu bookmarks) and tags at a commit, as small chips linking to their history. */
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import type { RefLabel } from "../../lib/code.ts";
import Icon from "../ui/Icon.vue";
import { repoParams } from "../../lib/paths.ts";

defineProps<{ labels: readonly RefLabel[]; org: string; repo: string }>();

const styles = {
	list: css({ display: "inline-flex", flexWrap: "wrap", gap: "1", flexShrink: 0 }),
	chip: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1",
		px: "1.5",
		borderRadius: "sm",
		borderWidth: "1px",
		borderColor: "border.default",
		fontFamily: "mono",
		fontSize: "xs",
		color: "fg.muted",
		bg: "bg.subtle",
		_hover: { color: "accent.fg", borderColor: "accent.border" },
	}),
};
</script>

<template>
	<span v-if="labels.length" :class="styles.list">
		<RouterLink
			v-for="label in labels"
			:key="`${label.kind}:${label.name}`"
			:to="{ name: 'changes', params: { ...repoParams(org, repo) }, query: { ref: label.name } }"
			:class="styles.chip"
			:title="label.kind === 'branch' ? `Bookmark ${label.name}` : `Tag ${label.name}`"
			data-testid="ref-label"
		>
			<Icon :name="label.kind === 'branch' ? 'branch' : 'tag'" :size="11" />{{ label.name }}
		</RouterLink>
	</span>
</template>
