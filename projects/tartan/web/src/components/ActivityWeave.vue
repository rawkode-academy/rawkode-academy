<script setup lang="ts">
/** Only use the changes already visible to the caller. The legend names the sample. */
import { computed } from "vue";
import { css } from "styled-system/css";
import { Weave } from "./ds/index.ts";
const props = defineProps<{ timestamps: number[]; noun: "commits" | "events" }>();
const days = computed(() => {
	const counts: Record<string, number> = {};
	for (const time of props.timestamps) {
		const date = new Date(time);
		if (!Number.isFinite(date.getTime())) continue;
		const key = date.toISOString().slice(0, 10);
		counts[key] = (counts[key] ?? 0) + 1;
	}
	return counts;
});
const end = computed(() => {
	const latest = Object.keys(days.value).sort().at(-1);
	return latest ? new Date(latest) : undefined;
});
const caption = css({ color: "fg.muted", fontSize: "sm", mb: "3" });
</script>

<template>
	<figure v-if="end">
		<Weave :days="days" :end="end" :weeks="12" />
		<figcaption :class="caption">12 weeks ending {{ end.toISOString().slice(0, 10) }} UTC, from {{ timestamps.length }} loaded {{ timestamps.length === 1 ? noun.slice(0, -1) : noun }}.</figcaption>
	</figure>
</template>
