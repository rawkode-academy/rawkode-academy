<script setup lang="ts">
/**
 * A repository's activity, woven: a square a day, its threads thicker the more changed.
 * Weekends are a band of lichen and each month starts with a heather thread, so the calendar
 * makes the check. This is the one tartan thing in the design.
 */
import { computed, useId } from "vue";
import { weave } from "@tartan/design-system/recipes";
import { cloth } from "../lib/weave.ts";

const props = withDefaults(
	defineProps<{
		/** Changes on each day, by ISO date: `{ "2026-12-23": 103 }`. */
		days: Record<string, number>;
		weeks?: number;
		/** The last day, today by default. */
		end?: Date;
	}>(),
	{ weeks: 26 },
);
const SIZE = 15;
const id = useId();
const made = computed(() => cloth(props.days, props.weeks, props.end ?? new Date()));
const width = computed(() => props.weeks * SIZE);
const height = 7 * SIZE;
const THREADS = [0.5, 0.62, 0.74, 0.92];
const styles = weave();
</script>

<template>
	<svg role="img" :viewBox="`0 0 ${width} ${height + 22}`" :class="styles.root" :style="{ maxWidth: `${width + 60}px` }" :aria-label="`${made.total.toLocaleString('en-GB')} changes in ${props.weeks} weeks`">
		<defs>
			<pattern v-for="(opacity, i) in THREADS" :id="`${id}-${i + 1}`" :key="i" width="4" height="4" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
				<rect :width="i + 1" height="4" :class="styles.thread" :opacity="opacity" />
			</pattern>
		</defs>
		<rect :width="width" :height="height" :class="styles.ground" />
		<rect :y="5 * SIZE" :width="width" :height="2 * SIZE" :class="styles.weekend" />
		<rect v-for="day in made.days" :key="day.date" :x="day.week * SIZE" :y="day.weekday * SIZE" :width="SIZE" :height="SIZE" :fill="`url(#${id}-${day.weight})`"><title>{{ day.said }}</title></rect>
		<template v-for="month in made.months" :key="month.week">
			<rect v-if="month.week > 0" :x="month.week * SIZE - 1" y="0" width="2" :height="height" :class="styles.month" />
			<text v-if="month.week < props.weeks - 1" :x="month.week * SIZE + (month.week ? 4 : 0)" :y="height + 17" :class="styles.label">{{ month.name }}</text>
		</template>
	</svg>
</template>
