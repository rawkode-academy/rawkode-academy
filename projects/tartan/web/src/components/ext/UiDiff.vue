<script setup lang="ts">
/**
 * A `diff`: the change `ref` names, against its first parent, through Pierre's `FileDiff`,
 * limited to `path`, with the extension's annotations under the lines they name. The forge
 * diffs a commit against its first parent, so a `base` other than that parent is named but not
 * used. While the diff loads, or if it cannot be read, the annotations stay readable as a list.
 */
import { parsePatchFiles, type FileDiffMetadata } from "@pierre/diffs";
import { computed } from "vue";
import { css } from "styled-system/css";
import { client } from "../../lib/client.ts";
import type { DiffNote } from "../../lib/code.ts";
import { useResource } from "../../lib/resource.ts";
import { isTone, type NodeOf } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import CodeDiff from "../code/CodeDiff.vue";
import Icon from "../ui/Icon.vue";
import Id from "../ui/Id.vue";
import { toneBadge } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"diff"> }>();
const ui = useUiContext();

const detail = useResource(
	(signal) => client.code.commit(ui.org, ui.repo, props.node.ref, signal),
	[() => props.node.ref],
);

const notes = computed<DiffNote[]>(() =>
	(props.node.annotations ?? []).filter((note) => !props.node.path || note.path === props.node.path)
);

const diffFiles = computed<FileDiffMetadata[]>(() => {
	const patch = detail.data.value?.patch;
	if (!patch) return [];
	try {
		return parsePatchFiles(patch, { cacheKeyPrefix: detail.data.value?.commit.sha })
			.flatMap((parsed) => parsed.files)
			.filter((file) => !props.node.path || file.name === props.node.path);
	} catch {
		return [];
	}
});

/** Whether `base` is the commit the forge diffs against. */
const baseIsParent = computed(() => {
	const base = props.node.base;
	const parent = detail.data.value?.commit.parents[0];
	return !base || (parent !== undefined && parent.startsWith(base.toLowerCase()));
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
	aside: css({ color: "fg.subtle", fontSize: "sm" }),
};
</script>

<template>
	<section :class="styles.root" aria-label="Changes">
		<div :class="styles.head">
			<Icon name="change" :size="14" />
			<span>Changes in</span> <Id :value="props.node.ref" :chars="12" />
			<template v-if="props.node.base"><span>against</span> <Id :value="props.node.base" :chars="12" /></template>
			<template v-if="props.node.path"><span>·</span> <code>{{ props.node.path }}</code></template>
			<span v-if="detail.data.value && !baseIsParent" :class="styles.aside">(shown against its parent)</span>
		</div>
		<div v-if="diffFiles.length > 0" :class="styles.body">
			<CodeDiff :files="diffFiles" diff-style="unified" :notes="notes" />
		</div>
		<p v-else-if="detail.data.value" :class="styles.none">No lines changed here.</p>
		<p v-else-if="files.length === 0" :class="styles.none">No annotations.</p>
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
