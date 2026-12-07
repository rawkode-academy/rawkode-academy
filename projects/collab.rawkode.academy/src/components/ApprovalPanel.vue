<script setup lang="ts">
import { button } from "@rawkodeacademy/design-system";
import { computed, ref } from "vue";
import { message, postAction } from "../lib/client.ts";
import type { Approval } from "../lib/queries.ts";

const props = defineProps<{
	reviewId: string;
	/** The current cut: approvals are always of it. */
	version: number;
	state: string;
	approvedVersion: number | null;
	approvals: Approval[];
	approvalSide: "partner" | "staff" | null;
	canApprove: boolean;
	partnerName: string;
	readOnly: boolean;
}>();

const busy = ref(false);
const error = ref("");
const by = (side: "partner" | "staff") => props.approvals.find((a) => a.side === side);
const sides = computed(() => [
	{ side: "partner" as const, label: props.partnerName, approval: by("partner") },
	{ side: "staff" as const, label: "Rawkode Academy", approval: by("staff") },
]);
const prompt = computed(() =>
	props.approvalSide === "staff"
		? `Approve cut ${props.version} for release. Once ${props.partnerName} approves this same cut it is published: Unlisted on YouTube, and encoded for the Academy.`
		: `Happy with cut ${props.version}? Approving tells us it is ready to publish. Once we approve the same cut, comments close and it is released.`,
);

const approve = async () => {
	busy.value = true;
	error.value = "";
	try {
		await postAction({ action: "approve", reviewId: props.reviewId, version: props.version });
		location.reload();
	} catch (cause) {
		error.value = message(cause);
		busy.value = false;
	}
};
</script>

<template>
	<section class="approval" aria-labelledby="approval-title">
		<h2 id="approval-title">
			<template v-if="approvedVersion !== null">Cut {{ approvedVersion }} is approved</template>
			<template v-else>Approval of cut {{ version }}</template>
		</h2>
		<ul class="sides">
			<li v-for="s in sides" :key="s.side" :class="{ done: s.approval }">
				<span class="who">{{ s.label }}</span>
				<span v-if="s.approval" class="status">Approved by {{ s.approval.approvedBy }}</span>
				<span v-else class="status">Waiting</span>
			</li>
		</ul>
		<template v-if="canApprove && !readOnly">
			<p class="prompt">{{ prompt }}</p>
			<button :class="button({ variant: 'solid' })" :disabled="busy" @click="approve">Approve cut {{ version }}</button>
		</template>
		<p v-else-if="approvedVersion === null && approvalSide === null && !readOnly" class="prompt">Your organisation's owners and admins approve cuts.</p>
		<p v-if="error" class="error" role="alert">{{ error }}</p>
	</section>
</template>

<style scoped>
.approval { margin: 0 0 1.5rem; padding: 1rem 1.25rem; border: 1px solid var(--colors-academy-border); border-radius: var(--radii-academy-m); background: var(--colors-academy-panel); display: grid; gap: 0.75rem; justify-items: start; font-family: var(--fonts-academy-text); color: var(--colors-academy-text); }
h2 { font-family: var(--fonts-academy-display); font-size: 1.0625rem; margin: 0; }
.sides { list-style: none; margin: 0; padding: 0; display: flex; gap: 0.5rem 1.5rem; flex-wrap: wrap; }
.sides li { display: flex; gap: 0.5rem; align-items: baseline; }
.who { font-weight: 700; font-size: 0.875rem; }
.status { font-family: var(--fonts-academy-mono); font-size: 0.8125rem; color: var(--colors-academy-text-muted); }
.done .status { color: var(--colors-academy-accent); }
.prompt { margin: 0; font-size: 0.9375rem; line-height: 1.5; max-width: 48rem; }
.error { color: var(--colors-academy-status-rust); margin: 0; }
@media (max-width: 40rem) { .approval button { width: 100%; min-height: 3rem; } }
</style>
