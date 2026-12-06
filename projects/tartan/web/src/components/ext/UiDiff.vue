<script setup lang="ts">
/**
 * A `diff`: names the change (`ref`, against `base`, limited to `path`) and lists the
 * extension's annotations by file and line. The gateway has no diff route yet, so the lines
 * themselves are not shown; the annotations stay readable without them.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { isTone, type NodeOf } from "../../lib/tartan-ui.ts";
import Icon from "../ui/Icon.vue";
import Id from "../ui/Id.vue";
import { toneBadge } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"diff"> }>();

const files = computed(() => {
	const byPath = new Map<string, NonNullable<NodeOf<"diff">["annotations"]>>();
	for (const note of props.node.annotations ?? []) {
		if (props.node.path && note.path !== props.node.path) continue;
		byPath.set(note.path, [...(byPath.get(note.path) ?? []), note]);
	}
	return [...byPath].map(([path, notes]) => ({ path, notes: [...notes].sort((a, b) => a.line - b.line) }));
});

const styles = {
	root: css({ bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", borderRadius: "lg", overflow: "hidden" }),
	head: css({ display: "flex", alignItems: "center", gap: "2", px: "4", h: "10", bg: "bg.subtle", fontSize: "md", flexWrap: "wrap" }),
	file: css({ "& + &": { borderTopWidth: "1px", borderColor: "border.default" } }),
	path: css({ px: "4", py: "2", fontFamily: "mono", fontSize: "sm", fontWeight: "semibold", borderBottomWidth: "1px", borderColor: "border.default" }),
	note: css({ display: "grid", gridTemplateColumns: "4rem auto minmax(0, 1fr)", alignItems: "center", gap: "2", px: "4", py: "1.5", fontSize: "md" }),
	line: css({ fontFamily: "mono", fontSize: "sm", color: "fg.subtle", textAlign: "right" }),
	none: css({ px: "4", py: "3", color: "fg.muted", fontSize: "md" }),
};
</script>

<template>
	<section :class="styles.root" aria-label="Changes">
		<div :class="styles.head">
			<Icon name="signature" :size="14" />
			<span>Changes in</span> <Id :value="props.node.ref" :chars="12" />
			<template v-if="props.node.base"><span>against</span> <Id :value="props.node.base" :chars="12" /></template>
			<template v-if="props.node.path"><span>·</span> <code>{{ props.node.path }}</code></template>
		</div>
		<p v-if="files.length === 0" :class="styles.none">No annotations.</p>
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
