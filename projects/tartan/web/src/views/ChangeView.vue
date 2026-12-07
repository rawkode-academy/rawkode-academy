<script setup lang="ts">
/**
 * One change: its description, change and commit ids, author, parents and signature, then its
 * diff against its first parent through Pierre's `FileDiff`, with Pierre's file tree of the
 * files it touched beside it. Extensions add panels below (`change.panel`), given the commit.
 */
import { parsePatchFiles, type FileDiffMetadata } from "@pierre/diffs";
import { computed, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { button, card } from "styled-system/recipes";
import CodeDiff from "../components/code/CodeDiff.vue";
import CodeTree from "../components/code/CodeTree.vue";
import ExtSlot from "../components/ext/ExtSlot.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { isNotFound } from "../lib/api.ts";
import { client } from "../lib/client.ts";
import { ancestorDirs, shortChange, statusOf, totals } from "../lib/code.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";

const props = defineProps<{ sha: string }>();
const { org, repo } = useRepo();

const detail = useResource(
	(signal) => client.code.commit(org.value, repo.value, props.sha, signal),
	[org, repo, () => props.sha],
);

/** The patch, file by file. A patch Pierre cannot read shows as no files rather than failing. */
const files = computed<FileDiffMetadata[]>(() => {
	const patch = detail.data.value?.patch;
	if (!patch) return [];
	try {
		return parsePatchFiles(patch, { cacheKeyPrefix: props.sha }).flatMap((parsed) => parsed.files);
	} catch {
		return [];
	}
});
const paths = computed(() => files.value.map((file) => file.name));
const status = computed(() => files.value.map((file) => ({ path: file.name, status: statusOf(file.type) })));
const expanded = computed(() => ancestorDirs(paths.value));
const sum = computed(() => totals(detail.data.value?.stats ?? []));

const STYLE_KEY = "tartan.diffStyle";
const diffStyle = ref<"split" | "unified">(
	globalThis.localStorage?.getItem(STYLE_KEY) === "unified" ? "unified" : "split",
);
watch(diffStyle, (value) => globalThis.localStorage?.setItem(STYLE_KEY, value));

const jump = (path: string) => {
	if (path.endsWith("/")) return;
	document.getElementById(`diff-${path}`)?.scrollIntoView({ behavior: "smooth", block: "start" });
};

const commitLink = (sha: string) => ({ name: "change", params: { org: org.value, repo: repo.value, sha } });
const browse = computed(() => ({ name: "code-tree", params: { org: org.value, repo: repo.value, rest: [props.sha] } }));
const signature = computed(() => ({ name: "commit-signature", params: { org: org.value, repo: repo.value, sha: props.sha } }));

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
};
</script>

<template>
	<MissingNotice
		v-if="isNotFound(detail.error.value)"
		:what="`change ${props.sha.slice(0, 12)}`"
		:back="{ name: 'changes', params: { org, repo } }"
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

		<div :class="styles.bar">
			<span :class="styles.stat">
				{{ sum.files }} {{ sum.files === 1 ? "file" : "files" }} changed,
				<span :class="styles.add">+{{ sum.additions }}</span>
				<span :class="styles.del">−{{ sum.deletions }}</span>
			</span>
			<span :class="styles.spacer" />
			<div :class="styles.segmented" role="group" aria-label="Diff layout">
				<button type="button" :aria-pressed="diffStyle === 'split'" @click="diffStyle = 'split'">Split</button>
				<button type="button" :aria-pressed="diffStyle === 'unified'" @click="diffStyle = 'unified'">Unified</button>
			</div>
		</div>

		<p v-if="files.length === 0" :class="[cardStyles.root, styles.none]">This change touches no files.</p>
		<div v-else :class="styles.layout">
			<aside :class="styles.side">
				<CodeTree :key="props.sha" :paths="paths" :expanded="expanded" :status="status" label="Changed files" @select="jump" />
			</aside>
			<CodeDiff :files="files" :diff-style="diffStyle" />
		</div>

		<div :class="styles.panels">
			<ExtSlot :org="org" :repo="repo" slot="change.panel" :view="{ ref: props.sha }" />
		</div>
	</template>
</template>
