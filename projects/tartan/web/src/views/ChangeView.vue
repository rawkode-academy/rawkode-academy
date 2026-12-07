<script setup lang="ts">
/**
 * One change: its description, change and commit ids, author, parents and signature, then its
 * diff against its first parent through Pierre's `FileDiff`, with Pierre's file tree of the
 * files it touched beside it. A Jujutsu change lists the revisions the forge has seen pushed,
 * and `?since=<sha>` shows what changed since an earlier revision instead (an interdiff).
 * Extensions add panels below (`change.panel`), given the commit.
 */
import { parsePatchFiles, type FileDiffMetadata } from "@pierre/diffs";
import { computed, ref, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { button, card } from "styled-system/recipes";
import CodeDiff from "../components/code/CodeDiff.vue";
import ConflictView from "../components/code/ConflictView.vue";
import RefLabels from "../components/code/RefLabels.vue";
import CodeTree from "../components/code/CodeTree.vue";
import ExtSlot from "../components/ext/ExtSlot.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { isNotFound } from "../lib/api.ts";
import { client } from "../lib/client.ts";
import { ancestorDirs, isConflictBookkeeping, shortChange, shortSha, statusOf, totals, type Revision } from "../lib/code.ts";
import { interdiff } from "../lib/interdiff.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useRefLabels } from "../lib/ref-labels.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";
import { repoParams } from "../lib/paths.ts";

const props = defineProps<{ sha: string }>();
const { org, repo } = useRepo();
const labelsAt = useRefLabels(org, repo);

const detail = useResource(
	(signal) => client.code.commit(org.value, repo.value, props.sha, signal),
	[org, repo, () => props.sha],
);

const route = useRoute();
/** The conflict Jujutsu recorded in this commit, read only when the commit says it has one. */
const conflicts = useResource(
	async (signal) => {
		const commit = detail.data.value?.commit;
		if (!commit?.conflicted) return null;
		return client.code.conflicts(org.value, repo.value, commit.sha, signal);
	},
	[org, repo, () => detail.data.value?.commit.sha],
);
const changeId = computed(() => detail.data.value?.commit.change_id ?? null);

/** The change's recorded revisions; none for a plain Git commit or when the forge can't say. */
const revisions = useResource<Revision[]>(
	async (signal) => {
		const id = changeId.value;
		if (!id) return [];
		try {
			return (await client.code.revisions(org.value, repo.value, id, signal)).revisions;
		} catch (error) {
			if (signal.aborted) throw error;
			return [];
		}
	},
	[org, repo, changeId],
);
const revisionList = computed(() => revisions.data.value ?? []);
const position = (sha: string) => revisionList.value.findIndex((r) => r.sha === sha);
const current = computed(() => position(props.sha));
const latest = computed(() => revisionList.value.at(-1));
const isLatest = computed(() => !latest.value || latest.value.sha === props.sha || current.value < 0);

/** The earlier revision `?since=` names, if it is one of this change's other revisions. */
const since = computed(() => {
	const sha = typeof route.query.since === "string" ? route.query.since : "";
	return sha && sha !== props.sha ? sha : null;
});
const compared = useResource(
	async (signal) => {
		const from = since.value;
		const to = detail.data.value;
		if (!from || !to) return null;
		const base = await client.code.commit(org.value, repo.value, from, signal);
		return interdiff(org.value, repo.value, base, to, signal);
	},
	[org, repo, since, () => detail.data.value?.commit.sha],
);

/** A patch, file by file. A patch Pierre cannot read shows as no files rather than failing. */
const parse = (patch: string | undefined, key: string): FileDiffMetadata[] => {
	if (!patch) return [];
	try {
		return parsePatchFiles(patch, { cacheKeyPrefix: key }).flatMap((parsed) => parsed.files);
	} catch {
		return [];
	}
};
const conflicted = computed(() => detail.data.value?.commit.conflicted === true);
/** Its files; a conflicted commit's Jujutsu bookkeeping is left out, so what remains is its first side. */
const files = computed<FileDiffMetadata[]>(() =>
	(since.value
		? parse(compared.data.value?.patch, `${since.value}..${props.sha}`)
		: parse(detail.data.value?.patch, props.sha)
	).filter((file) => !conflicted.value || !isConflictBookkeeping(file.name)),
);
const revisionLabel = (sha: string) => {
	const at = position(sha);
	return at >= 0 ? `revision ${at + 1}` : shortSha(sha);
};
const revisionLink = (sha: string) => ({ name: "change", params: { ...repoParams(org.value, repo.value), sha } });
const compareLink = (sha: string) => ({ ...revisionLink(props.sha), query: { since: sha } });
const parentLink = computed(() => revisionLink(props.sha));
/** What a `change.panel` contribution is told: the commit, and the change (its change id, else the commit). */
const changeView = computed(() => ({
	ref: props.sha,
	entity: { kind: "change", id: changeId.value ?? props.sha },
}));
const paths = computed(() => files.value.map((file) => file.name));
const status = computed(() => files.value.map((file) => ({ path: file.name, status: statusOf(file.type) })));
const expanded = computed(() => ancestorDirs(paths.value));
const sum = computed(() =>
	totals((detail.data.value?.stats ?? []).filter((stat) => !conflicted.value || !isConflictBookkeeping(stat.path))),
);

const STYLE_KEY = "tartan.diffStyle";
const diffStyle = ref<"split" | "unified">(
	globalThis.localStorage?.getItem(STYLE_KEY) === "unified" ? "unified" : "split",
);
watch(diffStyle, (value) => globalThis.localStorage?.setItem(STYLE_KEY, value));

const jump = (path: string) => {
	if (path.endsWith("/")) return;
	document.getElementById(`diff-${path}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
};

const commitLink = (sha: string) => ({ name: "change", params: { ...repoParams(org.value, repo.value), sha } });
const browse = computed(() => ({ name: "code-tree", params: { ...repoParams(org.value, repo.value), rest: [props.sha] } }));
const signature = computed(() => ({ name: "commit-signature", params: { ...repoParams(org.value, repo.value), sha: props.sha } }));

const cardStyles = card();
const styles = {
	head: css({ display: "grid", gap: "3", mb: "5" }),
	title: css({ fontSize: "2xl", fontWeight: "semibold", letterSpacing: "-0.01em", textWrap: "balance" }),
	body: css({ whiteSpace: "pre-wrap", fontFamily: "mono", fontSize: "sm", color: "fg.muted", bg: "bg.subtle", p: "3", borderRadius: "md" }),
	meta: css({ display: "flex", alignItems: "center", gap: "3", flexWrap: "wrap", fontSize: "md", color: "fg.muted" }),
	label: css({ fontSize: "sm", color: "fg.subtle" }),
	change: css({ fontFamily: "mono", color: "accent.fg", fontWeight: "semibold" }),
	trailers: css({ display: "grid", gridTemplateColumns: "auto 1fr", gap: "1 3", fontSize: "sm", "& dt": { color: "fg.subtle" } }),
	bar: css({ display: "flex", alignItems: "center", gap: "3", mb: "3", flexWrap: "wrap" }),
	stat: css({ fontSize: "md", fontVariantNumeric: "tabular-nums" }),
	add: css({ color: "success.fg" }),
	del: css({ color: "danger.fg" }),
	spacer: css({ flex: 1 }),
	segmented: css({
		display: "inline-flex",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		overflow: "hidden",
		"& button": { px: "2.5", h: "7", fontSize: "sm" },
		"& button[aria-pressed=true]": { bg: "bg.muted", fontWeight: "medium" },
	}),
	layout: css({ display: "grid", gridTemplateColumns: { base: "1fr", lg: "260px minmax(0, 1fr)" }, gap: "5", alignItems: "start" }),
	side: css({
		position: { lg: "sticky" },
		top: "4",
		h: { lg: "calc(100vh - 12rem)" },
		maxH: "calc(100vh - 12rem)",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
		display: { base: "none", lg: "block" },
	}),
	none: css({ color: "fg.muted", py: "6", textAlign: "center" }),
	panels: css({ mt: "6" }),
	revisions: css({ mb: "5" }),
	revisionRow: css({
		display: "grid",
		gridTemplateColumns: "auto auto minmax(0, 1fr) auto",
		alignItems: "center",
		gap: "3",
		px: "4",
		py: "2",
		fontSize: "md",
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
		"&[aria-current=true]": { bg: "accent.subtle" },
	}),
	revisionName: css({ fontWeight: "medium", minW: "24", _hover: { textDecoration: "underline" } }),
	notice: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "md", color: "fg.muted" }),
	conflicted: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1",
		px: "2",
		py: "0.5",
		borderRadius: "sm",
		fontSize: "sm",
		fontWeight: "medium",
		color: "danger.fg",
		bg: "danger.subtle",
	}),
	compareLink: css({ fontSize: "sm", color: "accent.fg", fontWeight: "medium", _hover: { textDecoration: "underline" } }),
};
</script>

<template>
	<MissingNotice
		v-if="isNotFound(detail.error.value)"
		:what="`change ${props.sha.slice(0, 12)}`"
		:back="{ name: 'changes', params: { ...repoParams(org, repo) } }"
		back-label="Back to changes"
	/>
	<ProblemAlert v-else-if="detail.error.value" :error="detail.error.value" @retry="detail.reload()" />
	<Skeleton v-else-if="!detail.data.value" :rows="10" />
	<template v-else>
		<header :class="styles.head">
			<h2 :class="styles.title">{{ detail.data.value.commit.subject || "(no description)" }}</h2>
			<pre v-if="detail.data.value.commit.body" :class="styles.body">{{ detail.data.value.commit.body }}</pre>
			<div :class="styles.meta">
				<template v-if="detail.data.value.commit.change_id">
					<span :class="styles.label">Change</span>
					<span :class="styles.change" :title="detail.data.value.commit.change_id">{{ shortChange(detail.data.value.commit.change_id) }}</span>
				</template>
				<span :class="styles.label">Commit</span>
				<Id :value="detail.data.value.commit.sha" :chars="12" />
				<RefLabels :labels="labelsAt(detail.data.value.commit.sha)" :org="org" :repo="repo" />
				<span v-if="detail.data.value.commit.conflicted" :class="styles.conflicted" data-testid="conflicted">
					<Icon name="alert" :size="13" /> Conflicted
				</span>
				<template v-for="parent in detail.data.value.commit.parents" :key="parent">
					<span :class="styles.label">Parent</span>
					<RouterLink :to="commitLink(parent)"><Id :value="parent" :chars="8" :copy="false" muted /></RouterLink>
				</template>
			</div>
			<div :class="styles.meta">
				<Icon name="user" :size="14" />
				<span>{{ detail.data.value.commit.author }}</span>
				<span :title="absoluteTime(Date.parse(detail.data.value.commit.author_date))">
					{{ relativeTime(Date.parse(detail.data.value.commit.author_date)) }}
				</span>
				<span :class="styles.spacer" />
				<RouterLink :to="signature" :class="button({ variant: 'ghost', size: 'sm' })"><Icon name="signature" :size="14" /> Signature</RouterLink>
				<RouterLink :to="browse" :class="button({ variant: 'outline', size: 'sm' })"><Icon name="code" :size="14" /> Browse files</RouterLink>
			</div>
			<dl v-if="detail.data.value.commit.trailers.length" :class="styles.trailers">
				<template v-for="(trailer, i) in detail.data.value.commit.trailers" :key="i">
					<dt>{{ trailer.key }}</dt>
					<dd>{{ trailer.value }}</dd>
				</template>
			</dl>
		</header>

		<section v-if="revisionList.length > 1" :class="[cardStyles.root, styles.revisions]" aria-labelledby="revisions-title">
			<div :class="cardStyles.header">
				<h3 id="revisions-title" :class="cardStyles.title">Revisions of this change</h3>
				<span v-if="!isLatest && latest" :class="styles.notice">
					<Icon name="history" :size="14" /> A newer revision exists.
					<RouterLink :to="revisionLink(latest.sha)" :class="styles.compareLink">See the latest</RouterLink>
				</span>
			</div>
			<div
				v-for="(revision, i) in revisionList"
				:key="revision.sha"
				:class="styles.revisionRow"
				:aria-current="revision.sha === props.sha"
				data-testid="revision"
			>
				<RouterLink :to="revisionLink(revision.sha)" :class="styles.revisionName">Revision {{ i + 1 }}</RouterLink>
				<Id :value="revision.sha" :chars="8" muted />
				<span :class="styles.meta" :title="absoluteTime(revision.seen_at)">
					pushed to {{ revision.ref_name.replace(/^refs\/(heads|tags)\//, "") }} · {{ relativeTime(revision.seen_at) }}
				</span>
				<span v-if="revision.sha === props.sha" :class="styles.label">this page</span>
				<span v-else-if="revision.sha === since" :class="styles.label">compared</span>
				<RouterLink
					v-else-if="i < current || current < 0"
					:to="compareLink(revision.sha)"
					:class="styles.compareLink"
					:aria-label="`Compare with revision ${i + 1}`"
				>
					Compare
				</RouterLink>
				<span v-else />
			</div>
		</section>

		<template v-if="!since && detail.data.value.commit.conflicted">
			<ProblemAlert v-if="conflicts.error.value" :error="conflicts.error.value" compact @retry="conflicts.reload()" />
			<Skeleton v-else-if="!conflicts.data.value" :rows="3" />
			<ConflictView v-else-if="conflicts.data.value.paths.length" :conflicts="conflicts.data.value" :diff-style="diffStyle" />
		</template>

		<div v-if="since" :class="styles.bar">
			<span :class="styles.stat" data-testid="interdiff-summary">
				Changes since {{ revisionLabel(since) }}, in the files either revision touches:
				{{ files.length }} {{ files.length === 1 ? "file differs" : "files differ" }}
			</span>
			<span :class="styles.spacer" />
			<RouterLink :to="parentLink" :class="button({ variant: 'ghost', size: 'sm' })">Show the diff against its parent</RouterLink>
			<div :class="styles.segmented" role="group" aria-label="Diff layout">
				<button type="button" :aria-pressed="diffStyle === 'split'" @click="diffStyle = 'split'">Split</button>
				<button type="button" :aria-pressed="diffStyle === 'unified'" @click="diffStyle = 'unified'">Unified</button>
			</div>
		</div>
		<div v-else :class="styles.bar">
			<span :class="styles.stat">
				<template v-if="conflicted">Side 1: </template>{{ sum.files }} {{ sum.files === 1 ? "file" : "files" }} changed,
				<span :class="styles.add">+{{ sum.additions }}</span>
				<span :class="styles.del">−{{ sum.deletions }}</span>
			</span>
			<span :class="styles.spacer" />
			<div :class="styles.segmented" role="group" aria-label="Diff layout">
				<button type="button" :aria-pressed="diffStyle === 'split'" @click="diffStyle = 'split'">Split</button>
				<button type="button" :aria-pressed="diffStyle === 'unified'" @click="diffStyle = 'unified'">Unified</button>
			</div>
		</div>

		<ProblemAlert v-if="since && compared.error.value" :error="compared.error.value" compact @retry="compared.reload()" />
		<Skeleton v-else-if="since && !compared.data.value" :rows="6" />
		<p v-else-if="files.length === 0" :class="[cardStyles.root, styles.none]">
			{{ since ? `The two revisions agree on every file this change touches.` : "This change touches no files." }}
		</p>
		<div v-else :class="styles.layout">
			<aside :class="styles.side">
				<CodeTree :key="`${since ?? ''}..${props.sha}`" :paths="paths" :expanded="expanded" :status="status" label="Changed files" @select="jump" />
			</aside>
			<CodeDiff :files="files" :diff-style="diffStyle" />
		</div>

		<div :class="styles.panels">
			<ExtSlot :org="org" :repo="repo" slot="change.panel" :view="changeView" />
		</div>
	</template>
</template>
