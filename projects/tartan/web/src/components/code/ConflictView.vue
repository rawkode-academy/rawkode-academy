<script setup lang="ts">
/**
 * A commit's unresolved Jujutsu conflict, file by file: what each side did to the base it
 * started from, as Pierre diffs, the way `jj` shows a conflict. Resolving it is the author's
 * job: they edit the files in a new change on top and push it.
 */
import { parsePatchFiles, type FileDiffMetadata } from "@pierre/diffs";
import { computed } from "vue";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { conflictSides, type Conflicts } from "../../lib/code.ts";
import { Icon } from "../ds/index.ts";
import CodeDiff from "./CodeDiff.vue";

const props = defineProps<{ conflicts: Conflicts; diffStyle?: "split" | "unified" }>();

const parse = (patch: string, key: string): FileDiffMetadata[] => {
	if (!patch) return [];
	try {
		return parsePatchFiles(patch, { cacheKeyPrefix: key }).flatMap((parsed) => parsed.files);
	} catch {
		return [];
	}
};

const files = computed(() =>
	props.conflicts.paths.map((conflict) => ({
		path: conflict.path,
		sides: conflictSides(conflict).map((side) => ({
			...side,
			files: parse(side.patch, `${props.conflicts.sha}:${conflict.path}:${side.side}`),
		})),
	})),
);

const cardStyles = card();
const styles = {
	root: css({ display: "grid", gap: "4", mb: "6" }),
	intro: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr)",
		gap: "3",
		alignItems: "start",
		px: "4",
		py: "3",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
	}),
	icon: css({ display: "grid", placeItems: "center", w: "7", h: "7", borderRadius: "md", bg: "danger.subtle", color: "danger.fg" }),
	introText: css({ display: "grid", gap: "1", pt: "0.5" }),
	title: css({ fontSize: "md", fontWeight: "semibold", color: "fg.default" }),
	hint: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty" }),
	path: css({ fontFamily: "mono", fontSize: "md", fontWeight: "semibold" }),
	body: css({ display: "grid", gap: "3", p: "4" }),
	side: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "sm", color: "fg.muted", fontWeight: "medium" }),
	note: css({ fontSize: "sm", color: "fg.subtle" }),
};
</script>

<template>
	<section :class="styles.root" aria-labelledby="conflicts-title">
		<div :class="styles.intro">
			<span :class="styles.icon"><Icon name="alert" :size="15" /></span>
			<div :class="styles.introText">
				<h3 id="conflicts-title" :class="styles.title">
					{{ conflicts.paths.length }} {{ conflicts.paths.length === 1 ? "file has" : "files have" }} an unresolved
					{{ conflicts.sides }}-sided conflict
				</h3>
				<p :class="styles.hint">
					Jujutsu recorded this conflict instead of stopping. Each side below shows what it changed from the base they share; resolve it in a
					new change on top and push that.
					<template v-if="conflicts.truncated"> Only the first {{ conflicts.paths.length }} files are listed.</template>
				</p>
			</div>
		</div>
		<article v-for="file in files" :key="file.path" :class="cardStyles.root" data-testid="conflict-file" :aria-label="file.path">
			<div :class="cardStyles.header">
				<span :class="[cardStyles.title, styles.path]"><Icon name="file" :size="15" /> {{ file.path }}</span>
			</div>
			<div :class="styles.body">
				<template v-for="side in file.sides" :key="side.side">
					<span :class="styles.side" data-testid="conflict-side">Side {{ side.side }}{{ side.deleted ? " deleted the file" : "" }}</span>
					<p v-if="!side.readable" :class="styles.note">Binary or too large to show.</p>
					<p v-else-if="side.files.length === 0 && !side.deleted" :class="styles.note">Left it as the base had it.</p>
					<CodeDiff v-else-if="side.files.length" :files="side.files" :diff-style="diffStyle" />
				</template>
			</div>
		</article>
	</section>
</template>
