<script setup lang="ts">
/**
 * One draft pull request: its title, description and branches, where it stands now, its
 * commits, and its diff (every file its commits touched, at the merge base against the head),
 * as the draft recorded the branches when it was opened. Extensions add panels below
 * (`change.panel`, given the head commit), so builds of the head show here as on its change.
 */
import { parsePatchFiles, type FileDiffMetadata } from "@pierre/diffs";
import { computed, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { card, segmented } from "styled-system/recipes";
import { Badge, Button } from "../components/ds/index.ts";
import CodeDiff from "../components/code/CodeDiff.vue";
import CodeTree from "../components/code/CodeTree.vue";
import ExtSlot from "../components/ext/ExtSlot.vue";
import PersonAvatar from "../components/ext/PersonAvatar.vue";
import MarkdownView from "../components/issues/MarkdownView.vue";
import PullStateBadge from "../components/pulls/PullStateBadge.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { isNotFound } from "../lib/api.ts";
import { client } from "../lib/client.ts";
import { ancestorDirs, shortChange, statusOf } from "../lib/code.ts";
import { personLabel } from "../lib/people.ts";
import { DIFF_COMMITS_MAX, pullCommits, pullDiff, pullStatus } from "../lib/pulls.ts";
import { repoParams } from "../lib/paths.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";

const props = defineProps<{ number: string }>();
const { org, repo } = useRepo();
const number = computed(() => Number.parseInt(props.number, 10));

const pull = useResource((signal) => client.pull(org.value, repo.value, number.value, signal), [org, repo, number]);
const status = useResource(
	async (signal) => (pull.data.value ? pullStatus(org.value, repo.value, pull.data.value, signal) : null),
	[org, repo, () => pull.data.value?.head_sha],
);
const range = useResource(
	async (signal) => (pull.data.value ? pullCommits(org.value, repo.value, pull.data.value, signal) : null),
	[org, repo, () => pull.data.value?.head_sha],
);
const diff = useResource(
	async (signal) => {
		const draft = pull.data.value;
		const commits = range.data.value;
		if (!draft || !commits) return null;
		return pullDiff(org.value, repo.value, draft, commits, signal);
	},
	[org, repo, () => range.data.value],
);

const files = computed<FileDiffMetadata[]>(() => {
	const patch = diff.data.value?.patch;
	if (!patch) return [];
	try {
		return parsePatchFiles(patch, { cacheKeyPrefix: `pull-${number.value}-${pull.data.value?.head_sha}` }).flatMap((parsed) => parsed.files);
	} catch {
		return [];
	}
});
const paths = computed(() => files.value.map((file) => file.name));
const fileStatus = computed(() => files.value.map((file) => ({ path: file.name, status: statusOf(file.type) })));
const expanded = computed(() => ancestorDirs(paths.value));

const STYLE_KEY = "tartan.diffStyle";
const diffStyle = ref<"split" | "unified">(globalThis.localStorage?.getItem(STYLE_KEY) === "unified" ? "unified" : "split");
watch(diffStyle, (value) => globalThis.localStorage?.setItem(STYLE_KEY, value));
const jump = (path: string) => {
	if (path.endsWith("/")) return;
	document.getElementById(`diff-${path}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
};

const changeLink = (sha: string) => ({ name: "change", params: { ...repoParams(org.value, repo.value), sha } });
const treeAt = (sha: string) => ({ name: "code-tree", params: { ...repoParams(org.value, repo.value), rest: [sha] } });
const back = computed(() => ({ name: "pulls", params: { ...repoParams(org.value, repo.value) } }));
/** What a `change.panel` contribution is told: the head commit. */
const panelView = computed(() => ({
	ref: pull.data.value?.head_sha ?? "",
	entity: { kind: "change", id: pull.data.value?.head_sha ?? "" },
}));

const cardStyles = card();
const segmentedStyles = segmented();
const styles = {
	head: css({ display: "grid", gap: "3", mb: "6" }),
	titleRow: css({ display: "flex", alignItems: "flex-start", gap: "4", flexWrap: "wrap" }),
	title: css({ flex: "1 1 20rem", minW: 0, fontSize: { base: "xl", md: "2xl" }, fontWeight: "semibold", letterSpacing: "-0.015em", textWrap: "balance" }),
	number: css({ color: "fg.muted", fontWeight: "normal" }),
	actions: css({ display: "flex", alignItems: "center", gap: "2", flexShrink: 0 }),
	byline: css({ display: "flex", alignItems: "center", gap: "2", flexWrap: "wrap", fontSize: "md", color: "fg.muted" }),
	who: css({ fontWeight: "medium", color: "fg.default" }),
	branch: css({ fontFamily: "mono", fontSize: "sm", color: "fg.default", bg: "bg.subtle", px: "1.5", py: "0.5", borderRadius: "sm" }),
	ids: css({ display: "flex", alignItems: "center", columnGap: "4", rowGap: "2", flexWrap: "wrap", fontSize: "sm", color: "fg.muted" }),
	idPart: css({ display: "inline-flex", alignItems: "center", gap: "1.5", minW: 0 }),
	label: css({ fontSize: "sm", color: "fg.subtle" }),
	description: css({ px: "5", py: "4" }),
	section: css({ mb: "6" }),
	commitRow: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr) auto", sm: "5.5rem minmax(0, 1fr) auto" },
		alignItems: "center",
		columnGap: "4",
		px: "5",
		minH: "11",
		py: "1.5",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		_hover: { bg: "bg.hover" },
	}),
	change: css({ display: { base: "none", sm: "block" }, fontFamily: "mono", fontSize: "sm", color: "fg.muted" }),
	subject: css({
		fontWeight: "medium",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		minW: 0,
		_after: { content: '""', position: "absolute", inset: "0" },
	}),
	note: css({ px: "5", py: "3", fontSize: "sm", color: "fg.muted", borderTopWidth: "1px", borderColor: "border.subtle" }),
	bar: css({ display: "flex", alignItems: "center", gap: "3", mb: "4", flexWrap: "wrap" }),
	stat: css({ fontSize: "md", fontWeight: "medium", color: "fg.default" }),
	spacer: css({ flex: 1 }),
	layout: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "248px minmax(0, 1fr)", xl: "272px minmax(0, 1fr)" },
		gap: "6",
		alignItems: "start",
	}),
	side: css({
		position: { lg: "sticky" },
		top: "4",
		h: { lg: "min(calc(100dvh - 8rem), 32rem)" },
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		overflow: "hidden",
		display: { base: "none", lg: "block" },
	}),
	none: css({ color: "fg.muted", px: "5", py: "10", textAlign: "center", fontSize: "md" }),
	panels: css({ mt: "8", _empty: { display: "none" } }),
};
</script>

<template>
	<MissingNotice v-if="isNotFound(pull.error.value)" :what="`pull request #${props.number}`" :back="back" back-label="Back to pull requests" />
	<ProblemAlert v-else-if="pull.error.value" :error="pull.error.value" @retry="pull.reload()" />
	<Skeleton v-else-if="!pull.data.value" :rows="10" />
	<template v-else>
		<header :class="styles.head">
			<div :class="styles.titleRow">
				<h2 :class="styles.title">{{ pull.data.value.title }} <span :class="styles.number">#{{ pull.data.value.number }}</span></h2>
				<div :class="styles.actions">
					<Button :to="treeAt(pull.data.value.head_sha)" variant="outline" size="sm" icon="code">Browse files</Button>
				</div>
			</div>
			<div :class="styles.byline">
				<PullStateBadge :state="status.data.value?.state ?? null" />
				<PersonAvatar :id="pull.data.value.author" size="sm" />
				<span :class="styles.who">{{ personLabel(pull.data.value.author) }}</span>
				<span>wants to merge</span>
				<span :class="styles.branch" data-testid="pull-head">{{ pull.data.value.head }}</span>
				<span>into</span>
				<span :class="styles.branch" data-testid="pull-base">{{ pull.data.value.base }}</span>
			</div>
			<div :class="styles.ids">
				<span :class="styles.idPart">
					<span :class="styles.label">Head</span>
					<RouterLink :to="changeLink(pull.data.value.head_sha)"><Id :value="pull.data.value.head_sha" :chars="7" bare :copy="false" /></RouterLink>
				</span>
				<span :class="styles.idPart">
					<span :class="styles.label">Base when opened</span>
					<RouterLink :to="changeLink(pull.data.value.base_sha)"><Id :value="pull.data.value.base_sha" :chars="7" bare :copy="false" muted /></RouterLink>
				</span>
				<span v-if="status.data.value?.state === 'updated' && status.data.value.headTip" :class="styles.idPart">
					<span :class="styles.label">Branch now at</span>
					<RouterLink :to="changeLink(status.data.value.headTip)"><Id :value="status.data.value.headTip" :chars="7" bare :copy="false" /></RouterLink>
				</span>
			</div>
		</header>

		<section v-if="pull.data.value.body.trim()" :class="[cardStyles.root, styles.section]" aria-label="Description">
			<div :class="styles.description"><MarkdownView :source="pull.data.value.body" /></div>
		</section>

		<section :class="[cardStyles.root, styles.section]" aria-labelledby="pull-commits">
			<div :class="cardStyles.header">
				<h3 id="pull-commits" :class="cardStyles.title">
					Commits<template v-if="range.data.value"> · {{ range.data.value.commits.length }}</template>
				</h3>
			</div>
			<ProblemAlert v-if="range.error.value" :error="range.error.value" compact @retry="range.reload()" />
			<Skeleton v-else-if="!range.data.value" :rows="3" />
			<template v-else>
				<div v-for="commit in range.data.value.commits" :key="commit.sha" :class="styles.commitRow" data-testid="pull-commit">
					<span :class="styles.change">{{ commit.change_id ? shortChange(commit.change_id) : "–" }}</span>
					<RouterLink :to="changeLink(commit.sha)" :class="styles.subject" :title="absoluteTime(Date.parse(commit.commit_date))">
						{{ commit.subject || "(no description)" }}
					</RouterLink>
					<span :class="styles.label">{{ relativeTime(Date.parse(commit.commit_date)) }}</span>
				</div>
				<p v-if="range.data.value.mergeBase === null" :class="styles.note">
					No common commit with {{ pull.data.value.base }} in the last 200; showing the newest commits only.
				</p>
			</template>
		</section>

		<div :class="styles.bar">
			<span :class="styles.stat">{{ files.length }} {{ files.length === 1 ? "file" : "files" }} changed</span>
			<Badge v-if="diff.data.value?.partial" tone="warning" icon="alert">First {{ DIFF_COMMITS_MAX }} commits’ files only</Badge>
			<Badge v-if="diff.data.value?.skipped.length" tone="muted" :title="diff.data.value.skipped.join('\n')">
				{{ diff.data.value.skipped.length }} binary or large {{ diff.data.value.skipped.length === 1 ? "file" : "files" }} not shown
			</Badge>
			<span :class="styles.spacer" />
			<div :class="segmentedStyles.root" role="group" aria-label="Diff layout">
				<button type="button" :class="segmentedStyles.item" :aria-pressed="diffStyle === 'split'" @click="diffStyle = 'split'">Split</button>
				<button type="button" :class="segmentedStyles.item" :aria-pressed="diffStyle === 'unified'" @click="diffStyle = 'unified'">Unified</button>
			</div>
		</div>
		<ProblemAlert v-if="diff.error.value" :error="diff.error.value" compact @retry="diff.reload()" />
		<Skeleton v-else-if="!diff.data.value" :rows="6" />
		<p v-else-if="files.length === 0" :class="[cardStyles.root, styles.none]">No file differs from the merge base.</p>
		<div v-else :class="styles.layout">
			<aside :class="styles.side">
				<CodeTree :key="pull.data.value.head_sha" :paths="paths" :expanded="expanded" :status="fileStatus" label="Changed files" @select="jump" />
			</aside>
			<CodeDiff :files="files" :diff-style="diffStyle" />
		</div>

		<div :class="styles.panels">
			<ExtSlot :org="org" :repo="repo" slot="change.panel" :view="panelView" />
		</div>
	</template>
</template>
