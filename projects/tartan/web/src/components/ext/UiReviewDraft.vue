<script setup lang="ts">
/**
 * A `reviewDraft`: what the viewer is writing about a pull request, gathered from the page, and
 * the buttons that send it. While it is on the page, a specification takes answers and comments.
 */
import { computed, inject, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { css } from "styled-system/css";
import { pageSide } from "../../lib/layout.ts";
import { unscope } from "../../lib/paths.ts";
import { clearDraft, outdated, outgoing, reviewSession, takeSuggestions, unanswered, wantsChanges } from "../../lib/review-draft.ts";
import type { NodeOf, UiAction } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import { Button, Textarea } from "../ds";

const props = defineProps<{ node: NodeOf<"reviewDraft"> }>();
const context = useUiContext();

const session = computed(() => reviewSession(context.org, unscope(context.repo).repo, props.node.id));
watch([session, () => props.node], ([now, node], [before]) => {
	if (before && before !== now) before.node = null;
	now.node = node;
}, { immediate: true });
onBeforeUnmount(() => (session.value.node = null));

const total = computed(() => session.value.questions?.length ?? 0);
const missing = computed(() => unanswered(session.value).length);
const ready = computed(() => outgoing(session.value));
const answers = computed(() => ready.value.notes.filter((note) => note.kind === "answer").length);
const comments = computed(() => ready.value.notes.length - answers.value);
const something = computed(() => ready.value.notes.length > 0 || !!ready.value.body);
const changes = computed(() => wantsChanges(session.value));
const old = computed(() => outdated(session.value));
const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
const summary = computed(() =>
	[
		total.value ? `${total.value - missing.value} of ${count(total.value, "decision")} answered` : "",
		comments.value ? count(comments.value, "comment") : "",
	].filter(Boolean).join(", ")
);

const maySend = computed(() => context.may(props.node.comment.id));
const mayDecide = computed(() => context.may(props.node.decide.id));
const canApprove = computed(() => mayDecide.value && !props.node.noApprove);
const canSendBack = computed(() => mayDecide.value && !props.node.noSendBack);

const busy = ref<string | null>(null);
const send = async (which: string, action: UiAction, extra: Record<string, unknown> = {}) => {
	if (busy.value) return;
	busy.value = which;
	try {
		const result = await context.run(action, { ...action.payload, ...ready.value, ...extra });
		if (result) clearDraft(session.value);
	} catch {
		// Shown as a toast; the draft stays.
	} finally {
		busy.value = null;
	}
};

// On a phone the panel is on the page's Work side: a bar above the switch between the sides leads
// to it. The Work side is hidden while the page is read, so the bar goes to the body.
const panel = ref<HTMLElement | null>(null);
const inView = ref(false);
let observer: IntersectionObserver | undefined;
onMounted(() => {
	if (typeof IntersectionObserver === "undefined" || !panel.value) return;
	observer = new IntersectionObserver((entries) => (inView.value = entries.some((entry) => entry.isIntersecting)));
	observer.observe(panel.value);
});
onBeforeUnmount(() => observer?.disconnect());
const side = inject(pageSide, null);
const finish = async () => {
	if (side) side.value = "work";
	await nextTick();
	panel.value?.scrollIntoView({ block: "center", behavior: "smooth" });
};

const styles = {
	root: css({ display: "grid", gap: "3", gridTemplateColumns: "minmax(0, 1fr)", scrollMarginY: "20" }),
	buttons: css({ display: "grid", gap: "2" }),
	muted: css({ color: "fg.muted", fontSize: "sm" }),
	bar: css({
		display: { base: "flex", lg: "none" },
		position: "fixed",
		insetX: "0",
		// The height of the switch between Page and Work.
		bottom: "calc(70px + env(safe-area-inset-bottom))",
		zIndex: "sticky",
		alignItems: "center",
		justifyContent: "space-between",
		gap: "3",
		px: "4",
		pt: "3",
		pb: "3",
		bg: "bg.surface",
		borderTopWidth: "1px",
		borderColor: "border.default",
	}),
};
</script>

<template>
	<div v-if="maySend" ref="panel" :class="styles.root">
		<p v-if="summary" aria-live="polite">{{ summary }}</p>
		<Button v-if="missing && canApprove" size="sm" @click="takeSuggestions(session)">
			{{ missing === total ? "Take every suggestion" : "Take the suggestion for the rest" }}
		</Button>
		<p v-if="old" :class="styles.muted">Part of your draft is about an earlier version. Check that it still fits.</p>
		<Textarea v-model="session.draft.body" :rows="2" :maxlength="2000" placeholder="Anything about the whole (optional)" aria-label="Comment on the whole" />
		<div :class="styles.buttons">
			<Button
				v-if="canApprove"
				:variant="changes ? 'outline' : 'solid'"
				:disabled="missing > 0 || !!busy"
				:loading="busy === 'approve'"
				@click="send('approve', props.node.decide, { decision: 'approve' })"
			>Approve</Button>
			<p v-if="canApprove && missing" :class="styles.muted">Answer {{ missing === 1 ? "the last decision" : `the ${missing} open decisions` }} to approve.</p>
			<Button
				v-if="canSendBack"
				:variant="changes ? 'solid' : 'outline'"
				:disabled="!something || !!busy"
				:loading="busy === 'back'"
				@click="send('back', props.node.decide, { decision: 'request_changes' })"
			>Send back</Button>
			<Button variant="ghost" :disabled="!something || !!busy" :loading="busy === 'comment'" @click="send('comment', props.node.comment)">
				Send without a verdict
			</Button>
		</div>
		<p v-if="props.node.noApprove" :class="styles.muted">{{ props.node.noApprove }}</p>
		<Teleport to="body">
			<div v-if="!inView" :class="styles.bar" data-review-bar>
				<span>{{ summary || "Your review" }}</span>
				<Button size="sm" variant="solid" @click="finish">{{ canApprove ? "Review and approve" : "Finish review" }}</Button>
			</div>
		</Teleport>
	</div>
</template>
