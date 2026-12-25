<script setup lang="ts">
/**
 * The code half of a repository's overview: its latest changes on the default branch and its
 * README. The two panels load independently once the branch is known. Empty repositories
 * still show just the setup steps.
 */
import WorkSide from "../WorkSide.vue";
import ActivityWeave from "../ActivityWeave.vue";
import { computed, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import DocumentView from "./DocumentView.vue";
import { Avatar, Button, Icon, Skeleton } from "../ds/index.ts";
import Id from "../ui/Id.vue";
import { client } from "../../lib/client.ts";
import { directoryAt, refsRead } from "../../lib/page-reads.ts";
import { readmeOf, shortChange, type Refs } from "../../lib/code.ts";
import { settings } from "../../lib/settings.ts";
import { useResource, type Resource } from "../../lib/resource.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { repoParams } from "../../lib/paths.ts";

/** `root`: a project's directory, whose README, files and changes are shown instead. */
const props = defineProps<{ org: string; repo: string; root?: string; refs?: Resource<Refs> }>();
const rootParts = computed(() => (props.root ?? "").split("/").filter(Boolean));
const emit = defineEmits<{ code: [hasCode: boolean] }>();

/** How many changes the overview lists before pointing at the full history. */
const RECENT = 5;

const repoSources = [() => props.org, () => props.repo, () => settings.sandbox];
const refs = props.refs ?? useResource((signal) => refsRead.take(signal, props.org, props.repo), repoSources);
const head = computed(() => refs.data.value?.head);
watch(head, (value) => emit("code", !!value));

// History also waits on server-side Jujutsu enrichment; a slow or failed history call should
// not hide a README that has already arrived (and vice versa). Watch the project root separately
// so switching paths cancels the old reads without refetching the repository's default branch.
const root = () => props.root ?? "";
const listing = useResource(async (signal) => {
	const branch = head.value;
	if (branch) return directoryAt(props.org, props.repo, branch.sha, root(), signal);
}, [head, root]);
const recent = useResource(async (signal) => {
	const branch = head.value;
	if (branch) return client.code.commits(props.org, props.repo, { ref: branch.name, path: root() || undefined, n: RECENT }, signal);
}, [head, root]);

const route = (name: string, extra: Record<string, unknown> = {}) => ({
	name,
	params: { ...repoParams(props.org, props.repo), ...extra },
});
const changeLink = (sha: string) => route("change", { sha });
const codeLink = computed(() =>
	route("code-tree", { rest: head.value ? [head.value.name, ...rootParts.value] : [] })
);
const readme = computed(() => (listing.data.value ? readmeOf(listing.data.value) : undefined));
const readmeLink = computed(() => {
	return head.value && readme.value ? route("code-blob", { rest: [head.value.name, ...rootParts.value, readme.value.name] }) : null;
});

const cardStyles = card();
const styles = {
	header: css({ flexWrap: "wrap" }),
	head: css({ display: "flex", flexWrap: "wrap", overflowWrap: "anywhere", alignItems: "center", gap: "2", minW: 0, "& svg": { color: "fg.muted" } }),
	branch: css({ display: "inline-flex", alignItems: "center", gap: "1", fontFamily: "mono", fontSize: "sm", color: "fg.subtle", fontWeight: "normal" }),
	links: css({ display: "flex", gap: "1", flexWrap: "wrap" }),
	list: css({ display: "grid" }),
	row: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr) auto", sm: "5.5rem minmax(0, 1fr) auto" },
		alignItems: "center",
		columnGap: "4",
		px: "5",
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
		// The whole row opens the change.
		_after: { content: '""', position: "absolute", inset: "0" },
		_focusVisible: { outline: "none", _after: { outline: "2px solid token(colors.accent.solid)", outlineOffset: "-2px" } },
	}),
	meta: css({ display: "flex", alignItems: "center", gap: "1.5", fontSize: "sm", color: "fg.muted", minW: 0 }),
	sha: css({ position: "relative", zIndex: 1, fontSize: "sm", "& [data-id]": { maxW: "none" } }),
	readme: css({ px: { base: "4", sm: "8" }, py: { base: "5", sm: "6" } }),
	empty: css({ px: "5", py: "4", fontSize: "sm", color: "fg.muted" }),
};
</script>

<template>
	<Skeleton v-if="refs.loading.value" :rows="3" />
	<template v-else-if="head">
		<WorkSide title="Recent activity">
		<ActivityWeave v-if="recent.data.value?.commits.length" :timestamps="recent.data.value.commits.map((commit) => Date.parse(commit.commit_date))" noun="commits" />
		<section :class="cardStyles.root" aria-labelledby="recent-title">
			<div :class="[cardStyles.header, styles.header]">
				<h2 id="recent-title" :class="[cardStyles.title, styles.head]">
					<Icon name="history" :size="15" /> Recent changes
					<span :class="styles.branch"><Icon name="branch" :size="12" />{{ head.name }}</span>
				</h2>
				<Button :to="route('changes')" size="xs" variant="ghost" icon-end="chevron-right">All changes</Button>
			</div>
			<Skeleton v-if="recent.loading.value" :rows="3" />
			<p v-else-if="recent.error.value" :class="styles.empty">Recent changes could not be loaded.</p>
			<div v-else :class="styles.list">
				<article v-for="commit in recent.data.value?.commits" :key="commit.sha" :class="styles.row" data-testid="recent-change">
					<span v-if="commit.change_id" :class="styles.change" :title="`Change ${commit.change_id}`">{{ shortChange(commit.change_id) }}</span>
					<span v-else :class="styles.noChange" title="A Git commit with no change id">–</span>
					<div :class="styles.text">
						<RouterLink :to="changeLink(commit.sha)" :class="styles.subject">{{ commit.subject || "(no description)" }}</RouterLink>
						<span :class="styles.meta" :title="absoluteTime(Date.parse(commit.commit_date))">
							<Avatar :name="commit.author" size="xs" />
							{{ commit.author }} · {{ relativeTime(Date.parse(commit.commit_date)) }}
						</span>
					</div>
					<span :class="styles.sha"><Id :value="commit.sha" :chars="7" bare muted /></span>
				</article>
			</div>
		</section>
		</WorkSide>

		<section :class="cardStyles.root" aria-label="README">
			<div :class="[cardStyles.header, styles.header]">
				<h2 :class="[cardStyles.title, styles.head]">
					<Icon name="file" :size="15" /> {{ readme?.name ?? "Files" }}
				</h2>
				<span :class="styles.links">
					<Button v-if="readmeLink" :to="readmeLink" size="xs" variant="ghost">View file</Button>
					<Button :to="codeLink" size="xs" variant="ghost" icon="code">Browse code</Button>
				</span>
			</div>
			<Skeleton v-if="listing.loading.value" :rows="3" />
			<p v-else-if="listing.error.value" :class="styles.empty">The files could not be loaded.</p>
			<div v-else-if="listing.data.value && readme" :class="styles.readme">
				<DocumentView
					:org="props.org"
					:repo="props.repo"
					:at="{ ref: head.name, sha: listing.data.value.sha }"
					:path="[...rootParts, readme.name].join('/')"
					:source="readme.contents"
				/>
			</div>
			<p v-else-if="listing.data.value" :class="styles.empty">
				No README in {{ props.root ? `${props.root} on ` : "the root of " }}{{ head.name }}.
				{{ listing.data.value.entries.length }} entries.
			</p>
		</section>
	</template>
</template>
