<script setup lang="ts">
/**
 * The code half of a repository's overview: its latest changes on the default branch and its
 * README. Renders nothing while the repository is empty or its Git host cannot be read, so
 * the overview falls back to the setup steps alone.
 */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import MarkdownView from "../issues/MarkdownView.vue";
import { Avatar, Button } from "../ds/index.ts";
import Icon from "../ui/Icon.vue";
import Id from "../ui/Id.vue";
import Skeleton from "../ui/Skeleton.vue";
import { client } from "../../lib/client.ts";
import { shortChange, type CommitPage, type RefHead, type TreeListing } from "../../lib/code.ts";
import { useResource } from "../../lib/resource.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { repoParams } from "../../lib/paths.ts";

/** `root`: a project's directory, whose README, files and changes are shown instead. */
const props = defineProps<{ org: string; repo: string; root?: string }>();
const rootParts = computed(() => (props.root ?? "").split("/").filter(Boolean));
const emit = defineEmits<{ code: [hasCode: boolean] }>();

/** How many changes the overview lists before pointing at the full history. */
const RECENT = 5;

interface Summary {
	head: RefHead;
	listing: TreeListing;
	recent: CommitPage;
}

const summary = useResource<Summary | null>(
	async (signal) => {
		try {
			const { head } = await client.code.refs(props.org, props.repo, signal);
			if (!head) {
				emit("code", false);
				return null;
			}
			const [listing, recent] = await Promise.all([
				client.code.tree(props.org, props.repo, head.sha, props.root ?? "", signal),
				client.code.commits(props.org, props.repo, { ref: head.name, path: props.root || undefined, n: RECENT }, signal),
			]);
			emit("code", true);
			return { head, listing, recent };
		} catch (error) {
			if (signal.aborted) throw error;
			emit("code", false);
			return null;
		}
	},
	[() => props.org, () => props.repo, () => props.root],
);

const route = (name: string, extra: Record<string, unknown> = {}) => ({
	name,
	params: { ...repoParams(props.org, props.repo), ...extra },
});
const changeLink = (sha: string) => route("change", { sha });
const codeLink = computed(() =>
	route("code-tree", { rest: summary.data.value ? [summary.data.value.head.name, ...rootParts.value] : [] })
);
const readmeLink = computed(() => {
	const s = summary.data.value;
	return s?.listing.readme ? route("code-blob", { rest: [s.head.name, ...rootParts.value, s.listing.readme.name] }) : null;
});

const cardStyles = card();
const styles = {
	head: css({ display: "flex", alignItems: "center", gap: "2", minW: 0, "& svg": { color: "fg.muted" } }),
	branch: css({ display: "inline-flex", alignItems: "center", gap: "1", fontFamily: "mono", fontSize: "sm", color: "fg.subtle", fontWeight: "normal" }),
	links: css({ display: "flex", gap: "1", flexShrink: 0 }),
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
	<Skeleton v-if="summary.loading.value && !summary.data.value" :rows="3" />
	<template v-else-if="summary.data.value">
		<section :class="cardStyles.root" aria-labelledby="recent-title">
			<div :class="cardStyles.header">
				<h2 id="recent-title" :class="[cardStyles.title, styles.head]">
					<Icon name="history" :size="15" /> Recent changes
					<span :class="styles.branch"><Icon name="branch" :size="12" />{{ summary.data.value.head.name }}</span>
				</h2>
				<Button :to="route('changes')" size="xs" variant="ghost" icon-end="chevron-right">All changes</Button>
			</div>
			<div :class="styles.list">
				<article v-for="commit in summary.data.value.recent.commits" :key="commit.sha" :class="styles.row" data-testid="recent-change">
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

		<section :class="cardStyles.root" aria-label="README">
			<div :class="cardStyles.header">
				<h2 :class="[cardStyles.title, styles.head]">
					<Icon name="file" :size="15" /> {{ summary.data.value.listing.readme?.name ?? "Files" }}
				</h2>
				<span :class="styles.links">
					<Button v-if="readmeLink" :to="readmeLink" size="xs" variant="ghost">View file</Button>
					<Button :to="codeLink" size="xs" variant="ghost" icon="code">Browse code</Button>
				</span>
			</div>
			<div v-if="summary.data.value.listing.readme" :class="styles.readme">
				<MarkdownView :source="summary.data.value.listing.readme.contents" />
			</div>
			<p v-else :class="styles.empty">
				No README in {{ props.root ? `${props.root} on ` : "the root of " }}{{ summary.data.value.head.name }}.
				{{ summary.data.value.listing.entries.length }} entries.
			</p>
		</section>
	</template>
</template>
