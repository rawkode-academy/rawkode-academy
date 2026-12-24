<script setup lang="ts">
/** Answers one open decision: with what is suggested, or in the viewer's own words. */
import { computed, nextTick, ref } from "vue";
import { css } from "styled-system/css";
import { type Question, type ReviewSession, saidAt, write, written } from "../../lib/review-draft.ts";
import { Textarea } from "../ds";
import SaidNotes from "./SaidNotes.vue";

const props = defineProps<{ session: ReviewSession | null; question: Question }>();

const said = computed(() => (props.session ? saidAt(props.session, props.question, props.question.question) : []));
const draft = computed({
	get: () => (props.session ? written(props.session, props.question, props.question.question) : null),
	set: (body) => props.session && write(props.session, props.question, body, props.question.question),
});
const suggested = computed(() => draft.value !== null && draft.value === props.question.suggested);
const other = computed(() => draft.value !== null && !suggested.value);
const area = ref<{ focus: () => void } | null>(null);
const pick = (own: boolean) => {
	if (own && other.value) return;
	draft.value = own ? "" : suggested.value ? null : props.question.suggested;
	if (own) void nextTick(() => area.value?.focus());
};

const styles = {
	root: css({ display: "grid", gap: "2.5", mt: "1", gridTemplateColumns: "minmax(0, 1fr)" }),
	choices: css({ display: "flex", flexWrap: "wrap", gap: "2" }),
	choice: css({
		px: "3",
		minH: { base: "11", md: "8" },
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		fontWeight: "medium",
		color: "fg.muted",
		cursor: "pointer",
		flexGrow: { base: 1, sm: 0 },
		focusRing: "outside",
		"&[aria-pressed=true]": { bg: "accent.subtle", color: "accent.fg", borderColor: "accent.border" },
	}),
};
</script>

<template>
	<div v-if="props.session?.node" :class="styles.root">
		<SaidNotes :notes="said" :sha="props.session.node.sha" />
		<div :class="styles.choices" role="group" :aria-label="`Answer: ${props.question.question}`">
			<button type="button" :class="styles.choice" :aria-pressed="suggested" @click="pick(false)">Take the suggestion</button>
			<button type="button" :class="styles.choice" :aria-pressed="other" @click="pick(true)">Answer something else</button>
		</div>
		<Textarea
			v-if="other"
			ref="area"
			:model-value="draft ?? ''"
			:rows="2"
			:maxlength="4000"
			placeholder="Your answer"
			:aria-label="`Your answer: ${props.question.question}`"
			@update:model-value="draft = $event ?? ''"
		/>
	</div>
</template>
