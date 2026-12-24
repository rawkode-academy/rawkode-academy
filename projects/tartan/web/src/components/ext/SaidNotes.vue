<script setup lang="ts">
/** Comments or answers from earlier in a review, each with who said it, when and about which version. */
import { css } from "styled-system/css";
import type { SaidNote } from "../../lib/tartan-ui.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import PersonDisplay from "../PersonDisplay.vue";

const props = defineProps<{ notes: SaidNote[]; sha: string }>();

const styles = {
	list: css({ display: "grid", gap: "2", w: "full" }),
	note: css({ borderLeftWidth: "2px", borderColor: "border.strong", ps: "3", display: "grid", gap: "0.5" }),
	who: css({ display: "flex", flexWrap: "wrap", gap: "1.5", fontSize: "sm", color: "fg.muted" }),
	body: css({ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }),
};
</script>

<template>
	<ul v-if="props.notes.length" :class="styles.list">
		<li v-for="(note, i) in props.notes" :key="i" :class="styles.note">
			<p :class="styles.who">
				<PersonDisplay v-if="note.by" :did="note.by" :agent="note.agent" />
				<time :title="absoluteTime(note.at)">{{ relativeTime(note.at) }}</time>
				<span v-if="note.sha !== props.sha">about an earlier version</span>
			</p>
			<p :class="styles.body">{{ note.body }}</p>
		</li>
	</ul>
</template>
