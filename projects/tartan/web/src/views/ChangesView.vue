<script setup lang="ts">
import ActivityWeave from "../components/ActivityWeave.vue";
import WorkSide from "../components/WorkSide.vue";
/**
 * A repository's history from a ref, newest first and grouped by day. Commits Jujutsu wrote
 * lead with their change id, which stays the same as a change is rewritten; the commit id
 * follows. `?path=` limits the history to one file or directory.
 */
import { computed, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { button, card } from "styled-system/recipes";
import { Avatar, Badge, Button, EmptyState, Icon, Skeleton } from "../components/ds/index.ts";
import RefLabels from "../components/code/RefLabels.vue";
import RefPicker from "../components/code/RefPicker.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { client } from "../lib/client.ts";
import { HISTORY_PAGE, historyRead, refsRead } from "../lib/page-reads.ts";
import { byDay, shortChange, type Commit } from "../lib/code.ts";
import { useRefLabels } from "../lib/ref-labels.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";
import { repoParams } from "../lib/paths.ts";

const { org, repo } = useRepo();
const route = useRoute();
const router = useRouter();
const labelsAt = useRefLabels(org, repo);

const path = computed(() => (typeof route.query.path === "string" ? route.query.path : ""));
const head = useResource((signal) => refsRead.take(signal, org.value, repo.value), [org, repo]);
const refName = computed(() =>
	typeof route.query.ref === "string" && route.query.ref ? route.query.ref : head.data.value?.head?.name ?? ""
);

const first = useResource(async (signal) => {
	if (!refName.value) return null;
	const ref = refName.value;
	const directory = path.value;
	const group = org.value;
	const name = repo.value;
	const branch = head.data.value?.head;
	if (!route.query.ref && branch) {
		// Use the parallel history only if the branch did not move underneath it.
		const pending = historyRead.claim(signal, group, name, "HEAD", directory);
		if (pending) {
			const page = await pending.catch(() => undefined);
			signal.throwIfAborted();
			if (page?.sha === branch.sha) return page;
		}
	}
	return historyRead.take(signal, group, name, ref, directory);
}, [org, repo, refName, path]);

const commits = ref<Commit[]>([]);
const more = ref(false);
const loadingMore = ref(false);
const moreError = ref<unknown>();
watch(() => first.data.value, (page) => {
	commits.value = page?.commits ?? [];
	more.value = page?.more ?? false;
	moreError.value = undefined;
});

const older = async () => {
	const sha = first.data.value?.sha;
	if (!sha) return;
	loadingMore.value = true;
	try {
		// Later pages name the commit the first resolved to, so they stay one history.
		const page = await client.code.commits(org.value, repo.value, {
			ref: sha,
			path: path.value,
			skip: commits.value.length,
			n: HISTORY_PAGE,
		});
		commits.value = [...commits.value, ...page.commits];
		more.value = page.more;
		moreError.value = undefined;
	} catch (error) {
		moreError.value = error;
	} finally {
		loadingMore.value = false;
	}
};

const groups = computed(() => byDay(commits.value));
const switchRef = (name: string) => void router.push({ query: { ...route.query, ref: name } });
const commitLink = (sha: string) => ({ name: "change", params: { ...repoParams(org.value, repo.value), sha } });
const browseLink = (sha: string) => ({
	name: path.value ? "code-blob" : "code-tree",
	params: { ...repoParams(org.value, repo.value), rest: [sha, ...path.value.split("/").filter(Boolean)] },
});
const treeAt = (sha: string) => ({ name: "code-tree", params: { ...repoParams(org.value, repo.value), rest: [sha] } });
const empty = computed(() => head.data.value?.head === null);

const cardStyles = card();
const styles = {
	bar: css({ display: "flex", alignItems: "center", gap: "3", mb: "4", flexWrap: "wrap" }),
	filter: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "8",
		pl: "2.5",
		pr: "1",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		fontSize: "sm",
		color: "fg.muted",
		minW: 0,
	}),
	path: css({ fontFamily: "mono", color: "fg.default", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	clear: css({ fontSize: "sm", color: "fg.muted", px: "1.5", borderRadius: "sm", _hover: { color: "accent.fg", bg: "bg.hover" } }),
	list: css({ display: "grid" }),
	day: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: { base: "4", sm: "5" },
		h: "9",
		fontSize: "sm",
		fontWeight: "medium",
		color: "fg.muted",
		bg: "bg.subtle",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		"section + section &": { borderTopWidth: "1px", borderTopColor: "border.default" },
		"& svg": { color: "fg.subtle" },
	}),
	row: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr) auto", sm: "5.5rem minmax(0, 1fr) auto auto" },
		px: { base: "4", sm: "5" },
		alignItems: "center",
		columnGap: "4",
		minH: "14",
		py: "2",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		_hover: { bg: "bg.hover" },
	}),
	change: css({ display: { base: "none", sm: "block" }, fontFamily: "mono", fontSize: "sm", color: "fg.muted" }),
	noChange: css({ display: { base: "none", sm: "block" }, fontFamily: "mono", fontSize: "sm", color: "fg.subtle" }),
	text: css({ minW: 0, display: "grid", gap: "0.5" }),
	subject: css({
		fontWeight: "medium",
		color: "fg.default",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		minW: 0,
		_after: { content: '""', position: "absolute", inset: "0" },
		_focusVisible: { outline: "none", _after: { outline: "2px solid token(colors.accent.solid)", outlineOffset: "-2px" } },
	}),
	meta: css({ display: "flex", alignItems: "center", gap: "1.5", fontSize: "sm", color: "fg.muted", minW: 0 }),
	line: css({ display: "flex", alignItems: "center", gap: "2", minW: 0, "& > a:not(:first-child), & > span": { position: "relative", zIndex: 1 } }),
	conflicted: css({ flexShrink: 0 }),
	sha: css({ position: "relative", zIndex: 1, display: { base: "none", sm: "block" }, fontSize: "sm", "& [data-id]": { maxW: "none" } }),
	actions: css({ position: "relative", zIndex: 1, display: "flex", alignItems: "center" }),
	more: css({ display: "flex", justifyContent: "center", mt: "4" }),
	empty: css({ px: "5", py: "10", textAlign: "center", fontSize: "md", color: "fg.muted" }),
};
</script>

<template>
	<WorkSide v-if="commits.length" title="Activity">
		<ActivityWeave :timestamps="commits.map((commit) => Date.parse(commit.commit_date))" noun="commits" />
	</WorkSide>
	<EmptyState v-if="empty" icon="history" title="No history yet" description="Push a branch and its changes appear here." />
	<div v-else>
		<div :class="styles.bar">
			<RefPicker v-if="refName" :org="org" :repo="repo" :current="refName" @select="switchRef" />
			<span v-if="path" :class="styles.filter">
				<Icon name="filter" :size="13" />
				<span :class="styles.path">{{ path }}</span>
				<RouterLink :to="{ query: { ...route.query, path: undefined } }" :class="styles.clear">Whole repository</RouterLink>
			</span>
		</div>
		<ProblemAlert v-if="first.error.value || head.error.value" :error="first.error.value ?? head.error.value" @retry="first.reload()" />
		<Skeleton v-else-if="!first.data.value" :rows="8" />
		<template v-else>
			<div v-if="commits.length === 0" :class="[cardStyles.root, styles.empty]">No changes touch this path.</div>
			<div v-else :class="cardStyles.root">
				<section v-for="group in groups" :key="group.day" :aria-label="group.day">
					<h2 :class="styles.day"><Icon name="calendar" :size="13" /> {{ group.day }}</h2>
					<div :class="styles.list">
						<article v-for="commit in group.commits" :key="commit.sha" :class="styles.row" data-testid="change-row">
							<span v-if="commit.change_id" :class="styles.change" :title="`Change ${commit.change_id}`">{{ shortChange(commit.change_id) }}</span>
							<span v-else :class="styles.noChange" title="A Git commit with no change id">–</span>
							<div :class="styles.text">
								<span :class="styles.line">
									<RouterLink :to="commitLink(commit.sha)" :class="styles.subject">{{ commit.subject || "(no description)" }}</RouterLink>
									<RefLabels :labels="labelsAt(commit.sha)" :org="org" :repo="repo" />
									<Badge
										v-if="commit.conflicted"
										:class="styles.conflicted"
										tone="danger"
										icon="alert"
										data-testid="conflicted"
										title="Jujutsu recorded an unresolved conflict in this change"
									>conflict</Badge>
								</span>
								<span :class="styles.meta" :title="absoluteTime(Date.parse(commit.commit_date))">
									<Avatar :name="commit.author" size="xs" />
									{{ commit.author }} · {{ relativeTime(Date.parse(commit.commit_date)) }}
								</span>
							</div>
							<span :class="styles.sha"><Id :value="commit.sha" :chars="7" bare muted /></span>
							<div :class="styles.actions">
								<RouterLink
									:to="path ? browseLink(commit.sha) : treeAt(commit.sha)"
									:class="button({ variant: 'ghost', size: 'sm', iconOnly: true })"
									title="Browse the files at this change"
								>
									<Icon name="code" :size="15" label="Browse files" />
								</RouterLink>
							</div>
						</article>
					</div>
				</section>
			</div>
			<ProblemAlert v-if="moreError" :error="moreError" compact @retry="older" />
			<div v-if="more" :class="styles.more">
				<Button :loading="loadingMore" icon="arrow-down" @click="older">
					{{ loadingMore ? "Loading…" : "Older changes" }}
				</Button>
			</div>
		</template>
	</div>
</template>
