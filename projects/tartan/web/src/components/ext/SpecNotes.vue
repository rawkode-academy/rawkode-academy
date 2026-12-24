<script setup lang="ts">
/**
 * What was said about one part of a specification, and the comment the viewer is writing about
 * it. Shows nothing where nobody can review.
 */
import { computed, nextTick, ref } from "vue";
import { css } from "styled-system/css";
import { type ReviewSession, saidAt, write, written } from "../../lib/review-draft.ts";
import { Button, Textarea } from "../ds";
import SaidNotes from "./SaidNotes.vue";

const props = defineProps<{ session: ReviewSession | null; path: string; headings: string[] }>();

const place = computed(() => ({ path: props.path, headings: props.headings }));
const said = computed(() => (props.session ? saidAt(props.session, place.value) : []));
const draft = computed({
	get: () => (props.session ? written(props.session, place.value) : null),
	set: (body) => props.session && write(props.session, place.value, body),
});
const area = ref<{ focus: () => void } | null>(null);
const start = () => {
	draft.value = "";
	void nextTick(() => area.value?.focus());
};
const label = computed(() => `Comment on ${props.headings.at(-1) ?? props.path}`);

const styles = {
	root: css({ display: "grid", gap: "2", justifyItems: "start", gridTemplateColumns: "minmax(0, 1fr)" }),
	draft: css({ display: "grid", gap: "2", w: "full", justifyItems: "start" }),
};
</script>

<template>
	<div v-if="props.session?.node" :class="styles.root">
		<SaidNotes :notes="said" :sha="props.session.node.sha" />
		<div v-if="draft !== null" :class="styles.draft">
			<Textarea
				ref="area"
				:model-value="draft"
				:rows="2"
				:maxlength="4000"
				placeholder="What should change?"
				:aria-label="label"
				@update:model-value="draft = $event ?? ''"
			/>
			<Button size="sm" variant="ghost" @click="draft = null">Discard comment</Button>
		</div>
		<Button v-else size="sm" variant="ghost" icon="comment" :aria-label="label" @click="start">Comment</Button>
	</div>
</template>
