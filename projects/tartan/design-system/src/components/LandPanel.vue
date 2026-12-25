<script setup lang="ts">
/**
 * Whether a pull request can land, what it is waiting for, and the button. It can be told to
 * land by itself once everything has passed.
 */
import { computed } from "vue";
import { css } from "@tartan/design-system/css";
import Button from "./Button.vue";
import Item from "./Item.vue";
import Section from "./Section.vue";
import Select from "./Select.vue";
import type { Option, Status, To } from "./types.ts";

export interface Check {
	name: string;
	status: Extract<Status, "passed" | "failed" | "running" | "waiting">;
	/** One line about it: "Running. main needs it." */
	meta?: string;
	to?: To;
	href?: string;
	/** main won't take the change without it. */
	required?: boolean;
	parts?: { name: string; status: Check["status"]; to?: To; href?: string }[];
}

const method = defineModel<string>("method");
const props = withDefaults(
	defineProps<{
		checks: Check[];
		methods: Option[];
		/** It lands by itself once the checks pass. */
		armed?: boolean;
		landed?: boolean;
		/** Why nobody can land it, whatever the checks say. */
		blocked?: string;
		loading?: boolean;
	}>(),
	{},
);
const emit = defineEmits<{ land: []; arm: []; disarm: [] }>();

const needed = computed(() => props.checks.filter((c) => c.required));
const failed = computed(() => needed.value.filter((c) => c.status === "failed"));
const left = computed(() => needed.value.filter((c) => c.status !== "passed"));
const count = (n: number) => (n === 1 ? "One check" : `${n} checks`);
const title = computed(() => {
	if (props.landed) return "This has landed";
	if (props.blocked) return props.blocked;
	if (failed.value.length) return `${count(failed.value.length)} failed`;
	if (!left.value.length) return "Ready to land";
	if (props.armed) return left.value.length === 1 ? `It lands when ${left.value[0]!.name} passes` : `It lands when ${left.value.length} checks pass`;
	return `${count(left.value.length)} to go`;
});
const SAID = { passed: "passed", failed: "failed", running: "running", waiting: "waiting" } as const;
const styles = {
	parts: css({ pl: "6.5" }),
	row: css({ display: "flex", flexWrap: "wrap", gap: "2.5", mt: "3.5", "& > :first-child": { flex: "1 1 11rem", w: "auto" }, "& > :last-child": { flex: "1 1 11.875rem" } }),
};
</script>

<template>
	<Section :title="title" lead>
		<template v-for="check in props.checks" :key="check.name">
			<Item :title="check.name" :status="check.status" :status-label="SAID[check.status]" :meta="check.meta" :to="check.to" :href="check.href" />
			<div v-if="check.parts?.length" :class="styles.parts">
				<Item v-for="part in check.parts" :key="part.name" size="sm" :title="part.name" :status="part.status" :to="part.to" :href="part.href"><template #end>{{ SAID[part.status] }}</template></Item>
			</div>
		</template>
		<div v-if="!props.landed && !props.blocked" :class="styles.row">
			<Select v-model="method" :options="props.methods" label="How it lands" />
			<Button v-if="!left.length" variant="solid" :loading="props.loading" @click="emit('land')">Land it</Button>
			<Button v-else-if="props.armed" :loading="props.loading" @click="emit('disarm')">Cancel landing</Button>
			<Button v-else variant="solid" :disabled="failed.length > 0" :loading="props.loading" @click="emit('arm')">Land when it passes</Button>
		</div>
	</Section>
</template>
