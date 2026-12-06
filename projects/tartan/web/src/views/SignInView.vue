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
import { button, card } from "styled-system/recipes";
import Icon from "../components/ui/Icon.vue";
import Logo from "../components/ui/Logo.vue";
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

const cardStyles = card();
const styles = {
	page: css({ display: "grid", placeItems: "center", minH: "60vh" }),
	box: css({ w: "full", maxW: "md" }),
	head: css({ display: "flex", alignItems: "center", gap: "3", mb: "4" }),
	title: css({ fontSize: "2xl", fontWeight: "semibold" }),
	body: css({ display: "grid", gap: "4" }),
	providers: css({ display: "grid", gap: "2" }),
	help: css({ fontSize: "md", color: "fg.muted", textWrap: "pretty" }),
	problem: css({
		display: "grid",
		gap: "1",
		borderWidth: "1px",
		borderColor: "warning.border",
		bg: "warning.subtle",
		borderRadius: "lg",
		p: "3",
	}),
	problemTitle: css({ fontWeight: "semibold", color: "warning.fg" }),
	server: css({ fontFamily: "mono", fontSize: "sm", wordBreak: "break-word", color: "fg.muted" }),
	dev: css({ borderTopWidth: "1px", borderColor: "border.default", pt: "4", display: "grid", gap: "2" }),
};
</script>

<template>
	<div :class="styles.page">
		<div :class="styles.box">
			<div :class="styles.head">
				<Logo :size="32" />
				<h1 :class="styles.title">Sign in to Tartan</h1>
			</div>
			<section :class="cardStyles.root">
				<div :class="[cardStyles.body, styles.body]">
					<div v-if="text" :class="styles.problem" role="alert" data-problem>
						<div :class="styles.problemTitle">{{ text.title }}</div>
						<div>{{ text.body }}</div>
						<div v-if="text.server" :class="styles.server" data-server-text>{{ text.server }}</div>
						<div>
							<button type="button" :class="button({ size: 'sm' })" @click="tryAgain">
								<Icon name="refresh" :size="14" /> Try again
							</button>
						</div>
					</div>

					<template v-if="signedIn && !text">
						<p :class="styles.help">
							You are signed in as <strong>{{ describeMe(signedIn) }}</strong>.
						</p>
						<a :href="returnTo" :class="button({ variant: 'solid' })">Continue</a>
					</template>

					<div v-else :class="styles.providers" data-providers>
						<form
							v-for="provider in providers?.providers ?? []"
							:key="provider.id"
							method="post"
							action="/-/auth/login"
							:data-provider="provider.id"
						>
							<input type="hidden" name="provider" :value="provider.id" />
							<input type="hidden" name="return_to" :value="returnTo" />
							<button type="submit" :class="button({ variant: 'solid' })" style="width: 100%">
								<Icon name="user" :size="14" /> Continue with {{ provider.name }}
							</button>
						</form>
						<div v-if="providersFailed" :class="styles.problem" role="alert" data-providers-failed>
							<div :class="styles.problemTitle">We couldn't load sign-in options.</div>
							<div>
								<button type="button" :class="button({ size: 'sm' })" @click="loadProviders">
									<Icon name="refresh" :size="14" /> Try again
								</button>
							</div>
						</div>
						<p v-else-if="providers && providers.providers.length === 0" :class="styles.help" data-no-providers>
							This forge has no sign-in provider configured. Ask its operator to add one under
							<code>auth: oidc:</code> in the deployment configuration.
						</p>
						<p v-else-if="providers" :class="styles.help">
							Your provider confirms who you are; the forge never sees your password. Once signed in,
							you can link your Atmosphere account in Settings to sign commits.
						</p>
					</div>

					<form
						v-if="devIdentity && !signedIn && devProvider"
						method="post"
						action="/-/auth/login"
						:class="styles.dev"
						data-dev-sign-in
					>
						<p :class="styles.help">This forge runs its development identity network.</p>
						<input type="hidden" name="provider" :value="devProvider.id" />
						<input type="hidden" name="login_hint" value="alice" />
						<input type="hidden" name="return_to" :value="returnTo" />
						<button type="submit" :class="button()">Sign in as alice</button>
					</form>
				</div>
			</section>
		</div>
	</div>
</template>
