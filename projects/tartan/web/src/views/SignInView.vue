<script setup lang="ts">
/**
 * Sign in with one of the forge's OpenID providers (design `oidc-accounts` D3, D15). Each
 * provider is a top-level form `POST /-/auth/login`, so the browser follows the forge's
 * redirect to the provider and keeps the cookie that binds the sign-in to it. Linking an
 * ATProto account for signing happens afterwards, in Settings.
 *
 * A failed sign-in comes back here with `?problem=<code>` and maybe `&outcome=<id>`. Only the
 * code and a known account status are read from the URL; hosts and server messages are read
 * once from `POST /-/auth/outcome`, which answers only the browser that ran the flow.
 * `return_to` survives every round trip, "try again" included.
 */
import { computed, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { Alert, Avatar, Button } from "../components/ds";
import Logo from "../components/ui/Logo.vue";
import { Tartan } from "../components/ds/index.ts";
import { describeMe, devIdentity, signedIn } from "../lib/account.ts";
import { client, loadAccount } from "../lib/client.ts";
import { type OutcomeDetails, problemText, safeReturnTo } from "../lib/signin.ts";
import type { AuthProviders } from "../lib/types.ts";

const route = useRoute();
const router = useRouter();

const one = (value: unknown): string | undefined =>
	typeof value === "string" ? value : Array.isArray(value) && typeof value[0] === "string" ? value[0] : undefined;

const problem = computed(() => one(route.query.problem));
const status = computed(() => one(route.query.status));
const outcome = computed(() => one(route.query.outcome));
const returnTo = computed(() => safeReturnTo(one(route.query.return_to)));

const details = ref<OutcomeDetails | null>(null);
const text = computed(() => (problem.value ? problemText(problem.value, status.value, details.value) : null));

/** Reads the failure's details once; anything but an answer leaves the generic words. */
const readOutcome = async () => {
	details.value = null;
	if (!problem.value || !outcome.value) return;
	try {
		details.value = await client.outcome(outcome.value, problem.value);
	} catch {
		details.value = null;
	}
};

/**
 * The providers; null until answered. Only an answered empty list means the forge has none:
 * a failed read says so and offers to try again.
 */
const providers = ref<AuthProviders | null>(null);
const providersFailed = ref(false);
const loadProviders = async () => {
	providersFailed.value = false;
	try {
		providers.value = await client.providers();
	} catch {
		providers.value = null;
		providersFailed.value = true;
	}
};

onMounted(() => {
	void loadAccount();
	void readOutcome();
	void loadProviders();
});
watch([problem, outcome], () => void readOutcome());

/** The development provider, which the devnet shortcut signs in as alice. */
const devProvider = computed(() => providers.value?.providers.find((p) => p.id === "devnet") ?? null);

const tryAgain = () => router.replace({ name: "sign-in", query: { return_to: returnTo.value } });

const styles = {
	page: css({ display: "grid", placeItems: "center", minH: "calc(100dvh - 12rem)", py: { base: "4", md: "10" } }),
	box: css({ w: "full", maxW: "26rem", display: "grid", gap: "5" }),
	card: css({
		position: "relative",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "lg",
		overflow: "hidden",
	}),
	stripe: css({ h: "16", borderBottomWidth: "1px", borderColor: "border.default" }),
	inner: css({ display: "grid", gap: "6", px: { base: "5", sm: "8" }, pt: { base: "7", sm: "9" }, pb: { base: "6", sm: "8" } }),
	brand: css({ display: "grid", justifyItems: "center", gap: "4", textAlign: "center" }),
	mark: css({
		display: "grid",
		placeItems: "center",
		w: "14",
		h: "14",
		borderRadius: "xl",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		boxShadow: "xs",
	}),
	title: css({ fontSize: "2xl", fontWeight: "semibold", letterSpacing: "-0.02em" }),
	tagline: css({ fontSize: "md", color: "fg.muted", mt: "1" }),
	providers: css({ display: "grid", gap: "3" }),
	help: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty", textAlign: "center", "& code": { fontSize: "xs" } }),
	signedIn: css({ display: "grid", gap: "4", justifyItems: "center", textAlign: "center" }),
	who: css({ display: "flex", alignItems: "center", gap: "2.5", fontSize: "md", color: "fg.muted" }),
	server: css({ fontFamily: "mono", fontSize: "sm", wordBreak: "break-word", mt: "1" }),
	dev: css({ display: "grid", gap: "3" }),
	or: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		fontSize: "xs",
		color: "fg.subtle",
		textTransform: "uppercase",
		letterSpacing: "0.06em",
		_before: { content: '""', flex: 1, h: "1px", bg: "border.default" },
		_after: { content: '""', flex: 1, h: "1px", bg: "border.default" },
	}),
	placeholder: css({ h: "10", borderRadius: "md", bg: "bg.subtle", borderWidth: "1px", borderColor: "border.default", animation: "pulse" }),
	retry: css({ mt: "2.5" }),
	markLift: css({ mt: "-16", bg: "bg.surface", boxShadow: "md", position: "relative" }),
	foot: css({ fontSize: "sm", color: "fg.subtle", textAlign: "center", textWrap: "pretty", px: "4" }),
};
</script>

<template>
	<div :class="styles.page">
		<div :class="styles.box">
			<section :class="styles.card" aria-labelledby="sign-in-title">
				<Tartan :class="styles.stripe" />
				<div :class="styles.inner">
					<div :class="styles.brand">
						<span :class="[styles.mark, styles.markLift]"><Logo :size="32" /></span>
						<div>
							<h1 id="sign-in-title" :class="styles.title">Sign in to Tartan</h1>
							<p :class="styles.tagline">Issues, boards and signed commits for your forge.</p>
						</div>
					</div>

					<Alert v-if="text" tone="warning" :title="text.title" role="alert" data-problem>
						<div>{{ text.body }}</div>
						<div v-if="text.server" :class="styles.server" data-server-text>{{ text.server }}</div>
						<div :class="styles.retry"><Button size="sm" icon="refresh" @click="tryAgain">Try again</Button></div>
					</Alert>

					<div v-if="signedIn && !text" :class="styles.signedIn">
						<p :class="styles.who">
							<Avatar :name="describeMe(signedIn)" size="sm" />
							<span>You are signed in as <strong>{{ describeMe(signedIn) }}</strong>.</span>
						</p>
						<Button :href="returnTo" variant="solid" size="lg" icon-end="chevron-right" full>Continue</Button>
					</div>

					<div v-else :class="styles.providers" data-providers>
						<form
							v-for="(provider, i) in providers?.providers ?? []"
							:key="provider.id"
							method="post"
							action="/-/auth/login"
							:data-provider="provider.id"
						>
							<input type="hidden" name="provider" :value="provider.id" />
							<input type="hidden" name="return_to" :value="returnTo" />
							<Button type="submit" :variant="i === 0 ? 'solid' : 'outline'" size="lg" icon="user" full>
								Continue with {{ provider.name }}
							</Button>
						</form>
						<div v-if="!providers && !providersFailed" :class="styles.placeholder" aria-busy="true" aria-label="Loading sign-in options" />
						<Alert v-if="providersFailed" tone="danger" title="We couldn't load sign-in options." data-providers-failed>
							<template #actions>
								<Button size="sm" icon="refresh" @click="loadProviders">Try again</Button>
							</template>
						</Alert>
						<p v-else-if="providers && providers.providers.length === 0" :class="styles.help" data-no-providers>
							This forge has no sign-in provider configured. Ask its operator to add one under
							<code>auth: oidc:</code> in the deployment configuration.
						</p>
					</div>

					<form
						v-if="devIdentity && !signedIn && devProvider"
						method="post"
						action="/-/auth/login"
						:class="styles.dev"
						data-dev-sign-in
					>
						<div :class="styles.or">Development</div>
						<p :class="styles.help">This forge runs its development identity network.</p>
						<input type="hidden" name="provider" :value="devProvider.id" />
						<input type="hidden" name="login_hint" value="alice" />
						<input type="hidden" name="return_to" :value="returnTo" />
						<Button type="submit" size="lg" full>Sign in as alice</Button>
					</form>
				</div>
			</section>
			<p v-if="providers && providers.providers.length > 0 && !(signedIn && !text)" :class="styles.foot">
				Your provider confirms who you are; the forge never sees your password. Once signed in,
				you can link your Atmosphere account in Settings to sign commits.
			</p>
		</div>
	</div>
</template>
