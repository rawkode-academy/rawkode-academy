<script setup lang="ts">
/**
 * A repository's draft pull requests, newest first: each one's title, branches, author and where
 * it stands now (merged once its head commit is in the base branch's history).
 */
import { ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Button } from "../components/ds/index.ts";
import PersonAvatar from "../components/ext/PersonAvatar.vue";
import PullStateBadge from "../components/pulls/PullStateBadge.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { client } from "../lib/client.ts";
import { personLabel } from "../lib/people.ts";
import { pullStatus, type PullState } from "../lib/pulls.ts";
import { repoParams } from "../lib/paths.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import type { DraftPull } from "../lib/types.ts";

const { org, repo } = useRepo();

const first = useResource((signal) => client.pulls(org.value, repo.value, {}, signal), [org, repo]);
const pulls = ref<DraftPull[]>([]);
const nextBefore = ref<number | null>(null);
const loadingMore = ref(false);
const moreError = ref<unknown>();
watch(() => first.data.value, (page) => {
	pulls.value = page?.pulls ?? [];
	nextBefore.value = page?.next_before ?? null;
	moreError.value = undefined;
});

const older = async () => {
	if (nextBefore.value === null) return;
	loadingMore.value = true;
	try {
		const page = await client.pulls(org.value, repo.value, { before: nextBefore.value });
		pulls.value = [...pulls.value, ...page.pulls];
		nextBefore.value = page.next_before;
		moreError.value = undefined;
	} catch (error) {
		moreError.value = error;
	} finally {
		loadingMore.value = false;
	}
};

/** Each listed pull's state, read once per pull; a failed read leaves it as a plain draft. */
const states = ref(new Map<number, PullState>());
watch(pulls, (list) => {
	for (const pull of list) {
		if (states.value.has(pull.number)) continue;
		void pullStatus(org.value, repo.value, pull)
			.then((status) => states.value.set(pull.number, status.state))
			.catch(() => undefined);
	}
});

const pullLink = (number: number) => ({ name: "pull", params: { ...repoParams(org.value, repo.value), number: String(number) } });

const cardStyles = card();
const styles = {
	row: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr) auto",
		alignItems: "center",
		columnGap: "4",
		px: { base: "4", sm: "5" },
		minH: "16",
		py: "2.5",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		_hover: { bg: "bg.hover" },
	}),
	number: css({ fontFamily: "mono", fontSize: "sm", color: "fg.muted", fontVariantNumeric: "tabular-nums" }),
	text: css({ minW: 0, display: "grid", gap: "1" }),
	title: css({
		fontWeight: "medium",
		color: "fg.default",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		_after: { content: '""', position: "absolute", inset: "0" },
		_focusVisible: { outline: "none", _after: { outline: "2px solid token(colors.accent.solid)", outlineOffset: "-2px" } },
	}),
	meta: css({ display: "flex", alignItems: "center", gap: "1.5", fontSize: "sm", color: "fg.muted", minW: 0, flexWrap: "wrap" }),
	branch: css({ fontFamily: "mono", fontSize: "sm", color: "fg.default", bg: "bg.subtle", px: "1.5", borderRadius: "sm" }),
	side: css({ position: "relative", zIndex: 1, display: "flex", alignItems: "center", gap: "3" }),
	more: css({ display: "flex", justifyContent: "center", mt: "4" }),
};
</script>

<template>
	<ProblemAlert v-if="first.error.value" :error="first.error.value" @retry="first.reload()" />
	<Skeleton v-else-if="!first.data.value" :rows="6" />
	<EmptyState
		v-else-if="pulls.length === 0"
		icon="pull"
		title="No pull requests yet"
		description="Push a branch and open a draft pull request for it, with Tartan’s MCP open_draft_pull_request tool."
	/>
	<template v-else>
		<div :class="cardStyles.root">
			<article v-for="pull in pulls" :key="pull.number" :class="styles.row" data-testid="pull-row">
				<span :class="styles.number">#{{ pull.number }}</span>
				<div :class="styles.text">
					<RouterLink :to="pullLink(pull.number)" :class="styles.title">{{ pull.title }}</RouterLink>
					<span :class="styles.meta">
						<span :class="styles.branch">{{ pull.head }}</span>
						<Icon name="chevron-right" :size="12" />
						<span :class="styles.branch">{{ pull.base }}</span>
						<span>· opened by {{ personLabel(pull.author) }}</span>
					</span>
				</div>
				<div :class="styles.side">
					<PullStateBadge :state="states.get(pull.number) ?? null" />
					<PersonAvatar :id="pull.author" role="Author" size="xs" />
				</div>
			</article>
		</div>
		<ProblemAlert v-if="moreError" :error="moreError" compact @retry="older" />
		<div v-if="nextBefore !== null" :class="styles.more">
			<Button :loading="loadingMore" icon="arrow-down" @click="older">{{ loadingMore ? "Loading…" : "Older pull requests" }}</Button>
		</div>
	</template>
</template>
