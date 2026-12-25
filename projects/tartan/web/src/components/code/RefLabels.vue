<script setup lang="ts">
/** The branches (Jujutsu bookmarks) and tags at a commit, as small chips linking to their history. */
import { RouterLink } from "vue-router";
import { css, cx } from "styled-system/css";
import { chip } from "styled-system/recipes";
import type { RefLabel } from "../../lib/code.ts";
import { Icon } from "../ds/index.ts";
import { repoParams } from "../../lib/paths.ts";

defineProps<{ labels: readonly RefLabel[]; org: string; repo: string }>();

const styles = {
	list: css({ display: "inline-flex", flexWrap: "wrap", gap: "1", flexShrink: 0 }),
	chip: cx(
		chip(),
		css({
			fontFamily: "mono",
			fontWeight: "normal",
			transitionProperty: "color, border-color",
			transitionDuration: "fast",
			"& svg": { color: "fg.subtle" },
			_hover: { color: "accent.fg", borderColor: "accent.border", "& svg": { color: "accent.fg" } },
		}),
	),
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
