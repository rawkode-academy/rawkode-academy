<script setup lang="ts">
/**
 * A `diff`: the change `ref` names, against its first parent, through Pierre's `FileDiff`,
 * limited to `path`, with the extension's annotations under the lines they name. With a `base`
 * other than that parent it is what `ref` adds to `base`: its commits, and one diff of their
 * files from where the two histories meet. While the diff loads, or if it cannot be read, the
 * annotations stay readable as a list.
 */
import { parsePatchFiles, type FileDiffMetadata } from "@pierre/diffs";
import { computed } from "vue";
import { css } from "styled-system/css";
import { client } from "../../lib/client.ts";
import type { DiffNote } from "../../lib/code.ts";
import { DIFF_COMMITS_MAX, pullCommits, pullDiff } from "../../lib/pulls.ts";
import { useResource } from "../../lib/resource.ts";
import { isTone, type NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import CodeDiff from "../code/CodeDiff.vue";
import { Icon } from "../ds/index.ts";
import Id from "../ui/Id.vue";
import { toneBadge } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"diff"> }>();
const ui = useUiContext();

const detail = useResource(
	(signal) => client.code.commit(ui.org, ui.repo, props.node.ref, signal),
	[() => props.node.ref],
);

/** Whether `base` is a commit other than the one the forge diffs against. */
const isRange = computed(() => {
	const base = props.node.base;
	const commit = detail.data.value?.commit;
	return Boolean(base && commit && !commit.parents[0]?.startsWith(base.toLowerCase()));
});

const range = useResource(
	async (signal) => {
		const head = detail.data.value?.commit.sha;
		if (!isRange.value || !head || !props.node.base) return null;
		const pull = { base_sha: props.node.base, head_sha: head };
		const found = await pullCommits(ui.org, ui.repo, pull, signal);
		return { ...found, ...(await pullDiff(ui.org, ui.repo, pull, found, signal)) };
	},
	[isRange, () => detail.data.value?.commit.sha, () => props.node.base],
);

/** The patch to show, null until it is read. */
const patch = computed(() => (isRange.value ? range.data.value?.patch : detail.data.value?.patch) ?? null);

const notes = computed<DiffNote[]>(() =>
	(props.node.annotations ?? []).filter((note) => !props.node.path || note.path === props.node.path)
);

const diffFiles = computed<FileDiffMetadata[]>(() => {
	if (!patch.value) return [];
	const key = `${isRange.value ? props.node.base : ""}${detail.data.value?.commit.sha}`;
	try {
		return parsePatchFiles(patch.value, { cacheKeyPrefix: key })
			.flatMap((parsed) => parsed.files)
			.filter((file) => !props.node.path || file.name === props.node.path);
	} catch {
		return [];
	}
});

/** Notes listed as text: all of them until the diff shows, then those on files it does not show. */
const files = computed(() => {
	const shown = new Set(diffFiles.value.map((file) => file.name));
	const byPath = new Map<string, DiffNote[]>();
	for (const note of notes.value) {
		if (shown.has(note.path)) continue;
		byPath.set(note.path, [...(byPath.get(note.path) ?? []), note]);
	}
	return [...byPath].map(([path, list]) => ({ path, notes: [...list].sort((a, b) => a.line - b.line) }));
});

const styles = {
	root: css({ bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", borderRadius: "lg", overflow: "hidden" }),
	head: css({ display: "flex", alignItems: "center", gap: "2", px: "4", h: "10", bg: "bg.subtle", fontSize: "md", flexWrap: "wrap" }),
	body: css({ p: "3" }),
	file: css({ "& + &": { borderTopWidth: "1px", borderColor: "border.default" } }),
	path: css({ px: "4", py: "2", fontFamily: "mono", fontSize: "sm", fontWeight: "semibold", borderBottomWidth: "1px", borderColor: "border.default" }),
	note: css({ display: "grid", gridTemplateColumns: "4rem auto minmax(0, 1fr)", alignItems: "center", gap: "2", px: "4", py: "1.5", fontSize: "md" }),
	line: css({ fontFamily: "mono", fontSize: "sm", color: "fg.subtle", textAlign: "right" }),
	none: css({ px: "4", py: "3", color: "fg.muted", fontSize: "md" }),
	commits: css({ px: "4", py: "2", borderBottomWidth: "1px", borderColor: "border.default", fontSize: "md" }),
	commit: css({ display: "flex", gap: "2", py: "0.5" }),
};
</script>

<template>
	<section :class="styles.root" aria-label="Changes">
		<div :class="styles.head">
			<Icon name="change" :size="14" />
			<span>Changes in</span> <Id :value="props.node.ref" :chars="12" />
			<template v-if="props.node.base"><span>against</span> <Id :value="props.node.base" :chars="12" /></template>
			<template v-if="props.node.path"><span>·</span> <code>{{ props.node.path }}</code></template>
		</div>
		<ol v-if="range.data.value" :class="styles.commits" aria-label="Commits">
			<li v-for="commit in range.data.value.commits" :key="commit.sha" :class="styles.commit">
				<Id :value="commit.sha" :chars="10" /> <span>{{ commit.subject }}</span>
			</li>
		</ol>
		<p v-if="range.error.value" :class="styles.none">These changes could not be read.</p>
		<div v-if="diffFiles.length > 0" :class="styles.body">
			<CodeDiff :files="diffFiles" diff-style="unified" :notes="notes" />
		</div>
		<p v-else-if="patch !== null" :class="styles.none">No lines changed here.</p>
		<p v-else-if="files.length === 0" :class="styles.none">No annotations.</p>
		<p v-if="range.data.value?.skipped.length" :class="styles.none">
			Not shown, binary or too large: {{ range.data.value.skipped.join(", ") }}
		</p>
		<p v-if="range.data.value?.partial" :class="styles.none">Only the files of the newest {{ DIFF_COMMITS_MAX }} commits are shown.</p>
		<div v-for="file in files" :key="file.path" :class="styles.file">
			<div :class="styles.path">{{ file.path }}</div>
			<div v-for="(note, index) in file.notes" :key="index" :class="styles.note">
				<span :class="styles.line">L{{ note.line }}</span>
				<span :class="toneBadge(isTone(note.tone) ? note.tone : 'neutral')">{{ note.tone ?? "note" }}</span>
				<span>{{ note.text }}</span>
			</div>
		</div>
	</section>
</template>
