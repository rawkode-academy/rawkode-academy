<script setup lang="ts">
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { Badge, Button, Comment, CommentBox, type Column, DataTable, Fact, Facts, Page, PageTitle, Picker, PlaceBar, Prose, Section, type Task, TaskList, Timeline } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { places } from "../data/index.ts";
import Tools from "../Tools.vue";

const side = ref<"main" | "work">("main");
const tasks = ref<Task[]>([
	{ id: "1", label: "CI slot metrics and the delta setting", note: "Tartan" },
	{ id: "2", label: "Collect whole-server metrics", note: "Rawkode Cloud" },
	{ id: "3", label: "Keep server names", note: "Telemetry Collector" },
	{ id: "4", label: "Daily table, job and checks", note: "Telemetry Collector" },
	{ id: "5", label: "Compare a week of summaries with the raw data" },
	{ id: "6", label: "Change retention.py once its tests pass", note: "Telemetry Collector" },
	{ id: "7", label: "Saved queries for CI rates, latency and capacity" },
]);
const done = computed(() => tasks.value.filter((t) => t.done).length);
const mine = ref(false);
const labels = ref<string[]>([]);
const known = [
	{ value: "telemetry", label: "Telemetry", hue: "woad" as const },
	{ value: "retention", label: "Retention", hue: "ochre" as const },
	{ value: "infrastructure", label: "Infrastructure", hue: "slate" as const },
	{ value: "costs", label: "Costs", hue: "moss" as const },
];
const chosen = computed(() => known.filter((l) => labels.value.includes(l.value)));
type Metric = { metric: string; by: string; kept: string };
const columns: Column<Metric>[] = [
	{ key: "metric", label: "Metric", sortable: true, width: "48%" },
	{ key: "by", label: "Split by" },
	{ key: "kept", label: "Kept as", width: "18%" },
];
const metrics: Metric[] = [
	{ metric: "tartan.ci.attempt.outcomes", by: "outcome", kept: "Total" },
	{ metric: "tartan.ci.attempt.duration", by: "outcome", kept: "Buckets" },
	{ metric: "tartan.ci.queue.duration", by: "none", kept: "Buckets" },
	{ metric: "tartan.operation.step.duration", by: "operation, step, outcome", kept: "Buckets" },
	{ metric: "tartan.actor.call.duration", by: "actor, action, status", kept: "Buckets" },
	{ metric: "tartan.actor.rpc.duration", by: "actor, action, status", kept: "Buckets" },
];
const said = ref<string[]>([]);
const text = ref("");
const say = (words: string) => {
	said.value.push(words);
	text.value = "";
};
const styles = {
	body: css({ maxW: "[48.75rem]", mt: "3.5" }),
	mono: css({ fontFamily: "mono", fontSize: "code", overflowWrap: "anywhere" }),
	muted: css({ color: "fg.muted" }),
	due: css({ color: "fg.muted", mt: "-2", mb: "3.5" }),
	labels: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "1.5" }),
	add: css({ color: "accent.fg", cursor: "pointer", borderRadius: "xs", focusRing: "outside", _hover: { textDecoration: "underline", textUnderlineOffset: "3px" } }),
};
</script>

<template>
	<Page v-model:side="side" title="Keep daily metric summaries for five years" main-label="Issue" work-label="Work">
		<template #place><PlaceBar :steps="places.issue" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Keep daily metric summaries for five years" number="4" summary="Opened by David Flanagan’s agent, yesterday" />
		<div :class="styles.body">
			<Prose size="lg">
				<p>Raw metrics are deleted after 90 days, so CI, latency and capacity can’t be compared year over year. Keep one daily summary for five years for a short named list, and work out weeks, months and quarters from the days.</p>
				<p>Everything not listed still expires at 90 days. Errors, logs, traces, product analytics and YouTube history keep their current policies.</p>
			</Prose>
			<Section title="Work" :count="`${done} of ${tasks.length} done`"><TaskList v-model="tasks" /></Section>
			<Section title="Metrics to keep" count="6 of 18">
				<DataTable :columns="columns" :rows="metrics" row-key="metric" density="compact"><template #cell-metric="{ value }"><span :class="styles.mono">{{ value }}</span></template></DataTable>
			</Section>
		</div>

		<template #tools><Tools /></template>
		<template #work>
			<Section :title="mine ? 'You’re on this' : 'Nobody is on this'" lead>
				<p :class="styles.due">It has to be live before 23 March 2027.</p>
				<Button :variant="mine ? 'outline' : 'solid'" @click="mine = !mine">{{ mine ? "Let it go" : "Take it on" }}</Button>
			</Section>
			<Section title="About it">
				<template #action><button type="button">Edit</button></template>
				<Facts>
					<Fact name="Type" value="Feature" />
					<Fact name="Labels">
						<span :class="styles.labels">
							<Badge v-for="l in chosen" :key="l.value" :hue="l.hue">{{ l.label }}</Badge>
							<Picker v-model="labels" multiple label="Labels" :options="known"><template #trigger><button type="button" :class="styles.add">{{ chosen.length ? "Change" : "Add a label" }}</button></template></Picker>
						</span>
					</Fact>
					<Fact name="Touches"><RouterLink to="/project">Tartan</RouterLink>, <RouterLink to="/repository">Rawkode Cloud</RouterLink>, <RouterLink to="/repository">Telemetry Collector</RouterLink></Fact>
					<Fact name="Due" value="23 March 2027" />
				</Facts>
			</Section>
			<Section title="Pull requests">
				<template #action><RouterLink to="/pull">Start one</RouterLink></template>
				<p :class="styles.muted">None yet. Mention 4 in one and it shows up here.</p>
			</Section>
			<Section title="Conversation">
				<Timeline v-if="said.length"><Comment v-for="(words, i) in said" :key="i" :author="{ name: 'David Flanagan' }" when="just now"><p>{{ words }}</p></Comment></Timeline>
				<CommentBox v-model="text" hide-label @submit="say"><template #actions><Button>Close it</Button></template></CommentBox>
			</Section>
		</template>
	</Page>
</template>
