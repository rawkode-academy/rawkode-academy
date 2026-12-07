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
import Icon from "../ui/Icon.vue";
import Id from "../ui/Id.vue";
import Skeleton from "../ui/Skeleton.vue";
import { client } from "../../lib/client.ts";
import { shortChange, type CommitPage, type RefHead, type TreeListing } from "../../lib/code.ts";
import { useResource } from "../../lib/resource.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { repoParams } from "../../lib/paths.ts";

const props = defineProps<{ org: string; repo: string }>();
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
				client.code.tree(props.org, props.repo, head.sha, "", signal),
				client.code.commits(props.org, props.repo, { ref: head.name, n: RECENT }, signal),
			]);
			emit("code", true);
			return { head, listing, recent };
		} catch (error) {
			if (signal.aborted) throw error;
			emit("code", false);
			return null;
		}
	},
	[() => props.org, () => props.repo],
);

const route = (name: string, extra: Record<string, unknown> = {}) => ({
	name,
	params: { ...repoParams(props.org, props.repo), ...extra },
});
const changeLink = (sha: string) => route("change", { sha });
const codeLink = computed(() => route("code-tree", { rest: summary.data.value ? [summary.data.value.head.name] : [] }));
const readmeLink = computed(() => {
	const s = summary.data.value;
	return s?.listing.readme ? route("code-blob", { rest: [s.head.name, s.listing.readme.name] }) : null;
});

const cardStyles = card();
const styles = {
	head: css({ display: "flex", alignItems: "center", gap: "2" }),
	branch: css({ fontFamily: "mono", fontSize: "sm", color: "fg.muted", fontWeight: "normal" }),
	links: css({ display: "flex", gap: "3" }),
	link: css({ fontSize: "sm", fontWeight: "medium", color: "accent.fg", _hover: { textDecoration: "underline" } }),
	row: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr) auto",
		alignItems: "center",
		gap: "3",
		px: "4",
		py: "2.5",
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
		_hover: { bg: "bg.subtle" },
	}),
	change: css({ fontFamily: "mono", fontSize: "sm", color: "accent.fg", minW: "20" }),
	noChange: css({ fontFamily: "mono", fontSize: "sm", color: "fg.subtle", minW: "20" }),
	text: css({ minW: 0, display: "grid", gap: "0.5" }),
	subject: css({ fontWeight: "medium", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", _hover: { textDecoration: "underline" } }),
	meta: css({ fontSize: "sm", color: "fg.muted" }),
	readme: css({ px: "6", py: "5" }),
};
</script>

<template>
	<Skeleton v-if="summary.loading.value && !summary.data.value" :rows="3" />
	<template v-else-if="summary.data.value">
		<section :class="cardStyles.root" aria-labelledby="recent-title">
			<div :class="cardStyles.header">
				<h2 id="recent-title" :class="[cardStyles.title, styles.head]">
					<Icon name="history" :size="16" /> Recent changes
					<span :class="styles.branch">on {{ summary.data.value.head.name }}</span>
				</h2>
				<RouterLink :to="route('changes')" :class="styles.link">All changes</RouterLink>
			</div>
			<div>
				<article v-for="commit in summary.data.value.recent.commits" :key="commit.sha" :class="styles.row" data-testid="recent-change">
					<span v-if="commit.change_id" :class="styles.change" :title="`Change ${commit.change_id}`">{{ shortChange(commit.change_id) }}</span>
					<span v-else :class="styles.noChange" title="A Git commit with no change id">–</span>
					<div :class="styles.text">
						<RouterLink :to="changeLink(commit.sha)" :class="styles.subject">{{ commit.subject || "(no description)" }}</RouterLink>
						<span :class="styles.meta" :title="absoluteTime(Date.parse(commit.commit_date))">
							{{ commit.author }} · {{ relativeTime(Date.parse(commit.commit_date)) }}
						</span>
					</div>
					<Id :value="commit.sha" :chars="8" muted />
				</article>
			</div>
		</section>

		<section :class="cardStyles.root" aria-label="README">
			<div :class="cardStyles.header">
				<h2 :class="[cardStyles.title, styles.head]">
					<Icon name="file" :size="16" /> {{ summary.data.value.listing.readme?.name ?? "Files" }}
				</h2>
				<span :class="styles.links">
					<RouterLink v-if="readmeLink" :to="readmeLink" :class="styles.link">View file</RouterLink>
					<RouterLink :to="codeLink" :class="styles.link">Browse code</RouterLink>
				</span>
			</div>
			<div v-if="summary.data.value.listing.readme" :class="styles.readme">
				<MarkdownView :source="summary.data.value.listing.readme.contents" />
			</div>
			<p v-else :class="[cardStyles.body, styles.meta]">
				No README at the root of {{ summary.data.value.head.name }}.
				{{ summary.data.value.listing.entries.length }} entries.
			</p>
		</section>
	</template>
</template>
