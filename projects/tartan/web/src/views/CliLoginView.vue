<script setup lang="ts">
/**
 * Approves `tt login` (design D16). `tt` opens this page with its loopback port, a `state`,
 * a PKCE challenge and its device name. Approve asks the forge for a one-time code and goes to
 * the loopback address the forge answers, always `http://127.0.0.1:<port>`; Cancel goes there
 * with `error=access_denied`. The router has already sent a visitor without a session to sign
 * in and back.
 */
import { computed, ref } from "vue";
import { useRoute } from "vue-router";
import { css } from "styled-system/css";
import { Alert, Button } from "../components/ds";
import { Icon } from "../components/ds/index.ts";
import Logo from "../components/ui/Logo.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { describeMe, signedIn } from "../lib/account.ts";
import { client } from "../lib/client.ts";
import { navigation } from "../lib/navigate.ts";

const route = useRoute();
const one = (value: unknown): string => (typeof value === "string" ? value : "");

const port = computed(() => {
	const text = one(route.query.port);
	const n = /^\d{1,5}$/.test(text) ? Number(text) : NaN;
	return n >= 1024 && n <= 65535 ? n : null;
});
const state = computed(() => one(route.query.state));
const challenge = computed(() => one(route.query.challenge));
const device = computed(() => one(route.query.device).slice(0, 64) || "this device");
const valid = computed(() =>
	port.value !== null && /^[A-Za-z0-9_-]{43}$/.test(state.value) && /^[A-Za-z0-9_-]{43}$/.test(challenge.value)
);
const forge = computed(() => globalThis.location?.host ?? "this forge");
const who = computed(() => (signedIn.value ? describeMe(signedIn.value) : ""));

const busy = ref(false);
const error = ref<unknown>();

const approve = async () => {
	if (!valid.value || busy.value || port.value === null) return;
	busy.value = true;
	error.value = undefined;
	try {
		const { redirect } = await client.approveCli({
			port: port.value,
			state: state.value,
			challenge: challenge.value,
			device: one(route.query.device).slice(0, 64),
		});
		navigation.assign(redirect);
	} catch (cause) {
		error.value = cause;
	} finally {
		busy.value = false;
	}
};

const cancel = () => {
	if (port.value === null) return;
	const query = new URLSearchParams({ error: "access_denied", state: state.value });
	navigation.assign(`http://127.0.0.1:${port.value}/forge?${query}`);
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
	question: css({ fontSize: "md", color: "fg.muted", textWrap: "pretty", "& strong": { color: "fg.default" } }),
	facts: css({
		display: "grid",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		bg: "bg.subtle",
		"& > div": { display: "flex", justifyContent: "space-between", gap: "3", px: "3.5", py: "2.5", fontSize: "md" },
		"& > div + div": { borderTopWidth: "1px", borderColor: "border.subtle" },
		"& dt": { color: "fg.muted" },
		"& dd": { fontWeight: "medium", textAlign: "right", overflowWrap: "anywhere", minW: 0 },
	}),
	help: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty", "& code": { fontSize: "xs" } }),
	actions: css({ display: "flex", flexDirection: "row-reverse", gap: "2", "& > *": { flex: 1 } }),
};
</script>

<template>
	<div :class="styles.page">
		<section :class="styles.card" aria-labelledby="cli-title">
			<div :class="styles.stripe" aria-hidden="true" />
			<div :class="styles.inner">
				<div :class="styles.pair" aria-hidden="true">
					<span :class="styles.tile"><Icon name="terminal" :size="22" /></span>
					<Icon name="move" :size="16" />
					<span :class="styles.tile"><Logo :size="28" /></span>
				</div>
				<div :class="styles.heading">
					<h1 id="cli-title" :class="styles.title">Approve tt</h1>
					<p v-if="valid" :class="styles.question" data-question>
						Allow <code>tt</code> on <strong>{{ device }}</strong> to act as <strong>{{ who }}</strong> on
						{{ forge }}?
					</p>
					<p v-else :class="styles.question">Let the tt command line act as you on this forge.</p>
				</div>
				<template v-if="valid">
					<dl :class="styles.facts">
						<div><dt>Device</dt><dd>{{ device }}</dd></div>
						<div><dt>Account</dt><dd>{{ who }}</dd></div>
						<div><dt>Forge</dt><dd>{{ forge }}</dd></div>
					</dl>
					<p :class="styles.help">
						It gets a session of its own, listed under Settings, which you can end at any time. Only approve
						a request you started with <code>tt login</code>.
					</p>
					<ProblemAlert v-if="error" :error="error" compact no-retry />
					<div :class="styles.actions">
						<Button variant="solid" size="lg" icon="check" :loading="busy" @click="approve">Approve</Button>
						<Button size="lg" :disabled="busy" @click="cancel">Cancel</Button>
					</div>
				</template>
				<Alert v-else tone="danger" title="This approval link is incomplete" role="alert">
					Run <code>tt login</code> again and open the address it prints.
				</Alert>
			</div>
		</section>
	</div>
</template>
