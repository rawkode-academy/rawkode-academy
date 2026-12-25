<script setup lang="ts">
/**
 * Answers `tt allow-main`: whether Git on one device may push to a repository's protected `main`
 * for a few minutes. `tt` opens this page with the id of its request; what is asked comes from the
 * forge, never from the address. Only the owner who asked can answer. `tt` learns the answer from
 * the forge, so the page has nowhere to go afterwards.
 */
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useRoute } from "vue-router";
import { css } from "styled-system/css";
import { Alert, Button } from "../components/ds";
import { Icon } from "../components/ds/index.ts";
import Logo from "../components/ui/Logo.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { ApiError, type AllowMainRequest } from "../lib/api.ts";
import { client } from "../lib/client.ts";

const route = useRoute();
const id = typeof route.query.request === "string" ? route.query.request : "";

const asked = ref<AllowMainRequest>();
const answered = ref<"allowed" | "denied">();
const busy = ref<"allow" | "deny">();
const error = ref<unknown>();
const gone = computed(() => error.value instanceof ApiError && error.value.status === 404);
const loading = new AbortController();

const load = async () => {
	error.value = undefined;
	try {
		asked.value = await client.allowMainRequest(id, loading.signal);
	} catch (cause) {
		if (!loading.signal.aborted) error.value = cause;
	}
};
onMounted(load);
onBeforeUnmount(() => loading.abort());

const answer = async (allow: boolean) => {
	if (busy.value) return;
	busy.value = allow ? "allow" : "deny";
	error.value = undefined;
	try {
		await client.answerAllowMain(id, allow);
		answered.value = allow ? "allowed" : "denied";
	} catch (cause) {
		error.value = cause;
	} finally {
		busy.value = undefined;
	}
};

const styles = {
	page: css({ display: "grid", placeItems: "center", minH: "calc(100dvh - 12rem)", py: { base: "4", md: "10" } }),
	card: css({
		w: "full",
		maxW: "30rem",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "lg",
		overflow: "hidden",
	}),
	stripe: css({ h: "1", backgroundImage: "token(gradients.sett)" }),
	inner: css({ display: "grid", gap: "5", px: { base: "5", sm: "8" }, pt: { base: "7", sm: "8" }, pb: { base: "6", sm: "8" } }),
	pair: css({ display: "flex", alignItems: "center", justifyContent: "center", gap: "3", color: "fg.subtle" }),
	tile: css({
		display: "grid",
		placeItems: "center",
		w: "12",
		h: "12",
		borderRadius: "xl",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		color: "fg.default",
		boxShadow: "xs",
	}),
	heading: css({ textAlign: "center", display: "grid", gap: "1" }),
	title: css({ fontSize: "2xl", fontWeight: "semibold", letterSpacing: "-0.02em" }),
	question: css({
		fontSize: "md",
		color: "fg.muted",
		textWrap: "pretty",
		overflowWrap: "anywhere",
		"& strong": { color: "fg.default" },
	}),
	help: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty", "& code": { fontSize: "xs" } }),
	actions: css({ display: "flex", flexDirection: "row-reverse", gap: "2", "& > *": { flex: 1 } }),
};
</script>

<template>
	<div :class="styles.page">
		<section :class="styles.card" aria-labelledby="allow-main-title">
			<div :class="styles.stripe" aria-hidden="true" />
			<div :class="styles.inner">
				<div :class="styles.pair" aria-hidden="true">
					<span :class="styles.tile"><Icon name="terminal" :size="22" /></span>
					<Icon name="move" :size="16" />
					<span :class="styles.tile"><Logo :size="28" /></span>
				</div>
				<div :class="styles.heading">
					<h1 id="allow-main-title" :class="styles.title">Push to a protected main</h1>
					<p v-if="asked && !answered" :class="styles.question" data-question>
						Allow Git on <strong>{{ asked.device }}</strong> to push to <code>main</code> of
						<strong>{{ asked.repo }}</strong> for {{ asked.minutes }} minutes?
					</p>
				</div>
				<Alert v-if="answered === 'allowed'" tone="success" title="Allowed" role="status">
					Push again within {{ asked?.minutes }} minutes. You can close this page.
				</Alert>
				<Alert v-else-if="answered === 'denied'" tone="neutral" title="Not allowed" role="status">
					Nothing changed. You can close this page.
				</Alert>
				<template v-else-if="asked">
					<p :class="styles.help">
						For that time, every push from there skips the rules that protect <code>main</code>, whoever runs it.
						Only allow a request you started with <code>tt allow-main</code>.
					</p>
					<ProblemAlert v-if="error" :error="error" compact no-retry />
					<div :class="styles.actions">
						<Button variant="solid" size="lg" icon="check" :loading="busy === 'allow'" :disabled="!!busy" @click="answer(true)">
							Allow
						</Button>
						<Button size="lg" :loading="busy === 'deny'" :disabled="!!busy" @click="answer(false)">Don't allow</Button>
					</div>
				</template>
				<Alert v-else-if="gone" tone="danger" title="This request is not open" role="alert">
					It was answered, has expired, or belongs to another account. Run <code>tt allow-main</code> again.
				</Alert>
				<ProblemAlert v-else-if="error" :error="error" @retry="load" />
			</div>
		</section>
	</div>
</template>
