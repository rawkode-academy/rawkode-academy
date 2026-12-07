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
import Icon from "../ui/Icon.vue";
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
	root: css({ display: "grid", gap: "3", mb: "5" }),
	intro: css({ display: "flex", alignItems: "center", gap: "2", px: "4", py: "3", color: "danger.fg", fontWeight: "medium" }),
	hint: css({ px: "4", pb: "3", fontSize: "sm", color: "fg.muted" }),
	file: css({ display: "grid", gap: "2", p: "3" }),
	path: css({ fontFamily: "mono", fontWeight: "semibold" }),
	side: css({ fontSize: "sm", color: "fg.muted", fontWeight: "medium" }),
	note: css({ fontSize: "sm", color: "fg.muted" }),
};
</script>

<template>
	<section :class="styles.root" aria-labelledby="conflicts-title">
		<div :class="cardStyles.root">
			<h3 id="conflicts-title" :class="styles.intro">
				<Icon name="alert" :size="16" />
				{{ conflicts.paths.length }} {{ conflicts.paths.length === 1 ? "file has" : "files have" }} an unresolved
				{{ conflicts.sides }}-sided conflict
			</h3>
			<p :class="styles.hint">
				Jujutsu recorded this conflict instead of stopping. Each side below shows what it changed from the base they share; resolve it in a
				new change on top and push that.
				<template v-if="conflicts.truncated"> Only the first {{ conflicts.paths.length }} files are listed.</template>
			</p>
		</div>
		<article v-for="file in files" :key="file.path" :class="[cardStyles.root, styles.file]" data-testid="conflict-file" :aria-label="file.path">
			<span :class="styles.path">{{ file.path }}</span>
			<template v-for="side in file.sides" :key="side.side">
				<span :class="styles.side" data-testid="conflict-side">
					Side {{ side.side }}{{ side.deleted ? " deleted the file" : "" }}
				</span>
				<p v-if="!side.readable" :class="styles.note">Binary or too large to show.</p>
				<p v-else-if="side.files.length === 0 && !side.deleted" :class="styles.note">Left it as the base had it.</p>
				<CodeDiff v-else-if="side.files.length" :files="side.files" :diff-style="diffStyle" />
			</template>
		</article>
	</section>
</template>
