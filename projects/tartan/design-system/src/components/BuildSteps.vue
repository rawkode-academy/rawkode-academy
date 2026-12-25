<script setup lang="ts">
/** The steps of a build in order, each with its log inside. The one running, or that failed, starts open. */
import { reactive, watch } from "vue";
import { steps } from "@tartan/design-system/recipes";
import Collapsible from "./Collapsible.vue";
import Icon from "./Icon.vue";
import StatusMark from "./StatusMark.vue";
import type { Status } from "./types.ts";

export interface BuildStep {
	id: string;
	/** The command, or what the step is called. */
	name: string;
	status: Extract<Status, "passed" | "failed" | "running" | "waiting">;
	time?: string;
	log?: string;
}

const props = defineProps<{ steps: BuildStep[] }>();
const open = reactive<Record<string, boolean>>({});
watch(
	() => props.steps.map((s) => [s.id, s.status] as const),
	(now) => {
		for (const [id, status] of now) open[id] ??= status === "running" || status === "failed";
	},
	{ immediate: true },
);
const SAID = { passed: "Passed", failed: "Failed", running: "Running", waiting: "Waiting" } as const;
const styles = steps();
</script>

<template>
	<ol :class="styles.root">
		<li v-for="step in props.steps" :key="step.id" :class="styles.step">
			<Collapsible v-model:open="open[step.id]" :disabled="!step.log">
				<template #trigger>
					<button :class="styles.trigger" :disabled="!step.log">
						<StatusMark :status="step.status" :label="SAID[step.status]" />
						<span :class="styles.name">{{ step.name }}</span>
						<span v-if="step.time" :class="styles.time">{{ step.time }}</span>
						<Icon v-if="step.log" name="chevron-down" :size="14" :class="styles.arrow" />
					</button>
				</template>
				<pre v-if="step.log" :class="styles.log" tabindex="0" :aria-label="`Log of ${step.name}`">{{ step.log }}</pre>
			</Collapsible>
		</li>
	</ol>
</template>
