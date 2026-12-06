<script setup lang="ts">
/**
 * The person's forge account and its identities (design `oidc-accounts` D4): the OpenID
 * identity they sign in with, and the ATProto account they linked for signing. Linking posts
 * the handle as a top-level form to `POST /-/auth/atproto/link`, so the browser follows the
 * forge's redirect to the person's authorization server; a failed link comes back to
 * Settings with `?problem=<code>`, read here the way the sign-in page reads its own.
 */
import { computed, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { badge, button, card, field } from "styled-system/recipes";
import { client, loadAccount } from "../../lib/client.ts";
import { signedIn } from "../../lib/account.ts";
import { type OutcomeDetails, problemText } from "../../lib/signin.ts";
import { notify } from "../../lib/toast.ts";
import type { AccountIdentity, AuthProviders } from "../../lib/types.ts";
import Icon from "../ui/Icon.vue";
import Id from "../ui/Id.vue";

const route = useRoute();
const router = useRouter();

const one = (value: unknown): string | undefined =>
	typeof value === "string" ? value : Array.isArray(value) && typeof value[0] === "string" ? value[0] : undefined;

const problem = computed(() => one(route.query.problem));
const status = computed(() => one(route.query.status));
const outcome = computed(() => one(route.query.outcome));
const details = ref<OutcomeDetails | null>(null);
const text = computed(() => (problem.value ? problemText(problem.value, status.value, details.value) : null));

const readOutcome = async () => {
	details.value = null;
	if (!problem.value || !outcome.value) return;
	try {
		details.value = await client.outcome(outcome.value, problem.value);
	} catch {
		details.value = null;
	}
};

const providers = ref<AuthProviders | null>(null);
onMounted(async () => {
	void readOutcome();
	try {
		providers.value = await client.providers();
	} catch {
		providers.value = null;
	}
});
watch([problem, outcome], () => void readOutcome());

const oidc = computed(() =>
	(signedIn.value?.identities ?? []).filter(
		(identity): identity is Extract<AccountIdentity, { kind: "oidc" }> => identity.kind === "oidc",
	)
);
const atproto = computed(() =>
	(signedIn.value?.identities ?? []).find(
		(identity): identity is Extract<AccountIdentity, { kind: "atproto" }> => identity.kind === "atproto",
	) ?? null
);
const providerName = (id: string) => providers.value?.providers.find((p) => p.id === id)?.name ?? id;
const canLink = computed(() => providers.value?.atproto_link ?? true);

const handle = ref("");
const busy = ref(false);
const dismiss = () => router.replace({ name: "settings" });

const unlink = async () => {
	busy.value = true;
	try {
		await client.unlinkAtproto();
		notify("Unlinked your ATProto account", "success");
		await loadAccount(true);
	} catch (cause) {
		notify(cause instanceof Error ? cause.message : String(cause), "danger");
	} finally {
		busy.value = false;
	}
};

const cardStyles = card();
const styles = {
	body: css({ display: "grid", gap: "4" }),
	row: css({ display: "grid", gap: "1.5" }),
	label: css({ fontSize: "md", fontWeight: "semibold" }),
	help: css({ fontSize: "md", color: "fg.muted", textWrap: "pretty" }),
	mono: css({ fontSize: "sm", minW: 0 }),
	identity: css({ display: "flex", alignItems: "center", gap: "2", flexWrap: "wrap" }),
	inline: css({ display: "flex", gap: "2", alignItems: "center" }),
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
};
</script>

<template>
	<section v-if="signedIn" :class="cardStyles.root" aria-labelledby="identity-title">
		<div :class="cardStyles.header"><h2 id="identity-title" :class="cardStyles.title">Account</h2></div>
		<div :class="[cardStyles.body, styles.body]" data-identities>
			<div v-if="text" :class="styles.problem" role="alert" data-problem>
				<div :class="styles.problemTitle">{{ text.title }}</div>
				<div>{{ text.body }}</div>
				<div v-if="text.server" :class="styles.server" data-server-text>{{ text.server }}</div>
				<div>
					<button type="button" :class="button({ size: 'sm' })" @click="dismiss">Dismiss</button>
				</div>
			</div>

			<div :class="styles.row">
				<div :class="styles.label">{{ signedIn.name || "Your account" }}</div>
				<div :class="styles.mono"><Id :value="signedIn.account" muted /></div>
			</div>

			<div :class="styles.row">
				<div :class="styles.label">Signs in with</div>
				<div v-for="identity in oidc" :key="`${identity.provider}:${identity.subject}`" :class="styles.identity" data-oidc-identity>
					<span :class="badge()">{{ providerName(identity.provider) }}</span>
					<span>{{ identity.email ?? identity.subject }}</span>
				</div>
				<p v-if="oidc.length === 0" :class="styles.help">An access token or operator path made this account.</p>
			</div>

			<div :class="styles.row">
				<div :class="styles.label">ATProto account</div>
				<template v-if="atproto">
					<div :class="styles.identity" data-atproto-identity>
						<strong>{{ atproto.handle ? `@${atproto.handle}` : atproto.did }}</strong>
						<span v-if="atproto.status !== 'active'" :class="badge({ tone: 'warning' })">{{ atproto.status }}</span>
					</div>
					<div :class="styles.mono"><Id :value="atproto.did" muted /></div>
					<p :class="styles.help">
						Commits you sign with <code>tt</code> are records in this account's repository. Unlinking keeps
						them, but the forge no longer counts this DID as you.
					</p>
					<div>
						<button type="button" :class="button({ size: 'sm' })" :disabled="busy" data-unlink @click="unlink">
							<Icon name="logout" :size="14" /> Unlink
						</button>
					</div>
				</template>
				<template v-else-if="canLink">
					<p :class="styles.help">
						Link your Atmosphere account, such as a Bluesky handle, to sign commits and tags with
						<code>tt</code>. You approve the link at your own server; the forge never sees your password.
					</p>
					<form method="post" action="/-/auth/atproto/link" :class="styles.inline" data-link-form>
						<input
							v-model="handle"
							name="handle"
							:class="field()"
							placeholder="alice.bsky.social"
							aria-label="Handle or DID"
							autocapitalize="off"
							spellcheck="false"
							required
						/>
						<input type="hidden" name="return_to" value="/#/-/settings" />
						<button type="submit" :class="button({ variant: 'solid', size: 'md' })">Link</button>
					</form>
				</template>
				<p v-else :class="styles.help">This forge is not set up to link ATProto accounts.</p>
			</div>
		</div>
	</section>
</template>
