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
import { field } from "styled-system/recipes";
import { Alert, Avatar, Badge, Button, Field } from "../ds";
import { client, loadAccount } from "../../lib/client.ts";
import { accessLine } from "../../lib/access.ts";
import { signedIn } from "../../lib/account.ts";
import { type OutcomeDetails, problemText } from "../../lib/signin.ts";
import { notify } from "../../lib/toast.ts";
import type { AccountIdentity, AuthProviders } from "../../lib/types.ts";
import CopyButton from "../ui/CopyButton.vue";
import { Icon } from "../ds/index.ts";
import Id from "../ui/Id.vue";
import { panel } from "./panel.ts";
import SettingsSection from "./SettingsSection.vue";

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

const linkedName = computed(() => (atproto.value?.handle ? `@${atproto.value.handle}` : atproto.value?.did ?? ""));

const styles = {
	profile: css({ display: "flex", alignItems: "center", gap: "4", minW: 0 }),
	name: css({ fontSize: "xl", fontWeight: "semibold", letterSpacing: "-0.01em" }),
	mono: css({ fontSize: "sm", minW: 0 }),
	server: css({ fontFamily: "mono", fontSize: "sm", wordBreak: "break-word", mt: "1" }),
	heading: css({
		px: { base: "4", sm: "5" },
		pt: "4",
		pb: "1",
		fontSize: "xs",
		fontWeight: "semibold",
		color: "fg.subtle",
		textTransform: "uppercase",
		letterSpacing: "0.06em",
	}),
	link: css({ display: "flex", gap: "2", alignItems: "flex-start", flexWrap: { base: "wrap", sm: "nowrap" } }),
	grow: css({ flex: "1 1 14rem", minW: 0 }),
	line: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "space-between",
		gap: "3",
		mt: "3",
		"& code": { fontFamily: "mono", fontSize: "xs", overflowWrap: "anywhere", minW: 0 },
	}),
	code: css({ "& code": { fontSize: "xs" } }),
};
</script>

<template>
	<SettingsSection
		v-if="signedIn"
		id="identity-title"
		title="Account"
		description="Who you are on this forge, how you sign in, and the ATProto account you sign commits with."
	>
		<div :class="panel.root" data-identities>
			<div v-if="text" :class="panel.body">
				<Alert tone="warning" :title="text.title" role="alert" data-problem>
					<div>{{ text.body }}</div>
					<div v-if="text.server" :class="styles.server" data-server-text>{{ text.server }}</div>
					<template #actions>
						<Button size="sm" @click="dismiss">Dismiss</Button>
					</template>
				</Alert>
			</div>

			<div :class="panel.body">
				<div :class="styles.profile">
					<Avatar :name="signedIn.name || signedIn.handle || signedIn.account" size="lg" />
					<div :class="panel.main">
						<div :class="styles.name">{{ signedIn.name || "Your account" }}</div>
						<div :class="styles.mono"><Id :value="signedIn.account" muted /></div>
					</div>
				</div>
			</div>

			<div :class="panel.divider" />
			<div :class="styles.heading">Signs in with</div>
			<ul :class="panel.rows" role="list">
				<li v-for="identity in oidc" :key="`${identity.provider}:${identity.subject}`" :class="panel.row" data-oidc-identity>
					<span :class="panel.tile"><Icon name="user" :size="16" /></span>
					<div :class="panel.main">
						<span :class="panel.primary">{{ identity.email ?? identity.subject }}</span>
						<span :class="panel.meta"><span>via {{ providerName(identity.provider) }}</span></span>
					</div>
				</li>
				<li v-if="oidc.length === 0" :class="panel.row">
					<p :class="panel.help">An access token or operator path made this account.</p>
				</li>
			</ul>

			<template v-if="signedIn.username">
				<div :class="panel.divider" />
				<div :class="styles.heading">Join a repository</div>
				<div :class="panel.body" data-access-username>
					<p :class="[panel.text, styles.code]">
						An owner of the repository can add you by your username, <code>{{ signedIn.username }}</code>. You
						don't need to send them anything.
					</p>
				</div>
			</template>
			<template v-else-if="oidc[0]">
				<div :class="panel.divider" />
				<div :class="styles.heading">Join a repository</div>
				<div :class="panel.body" data-access-line>
					<p :class="[panel.text, styles.code]">
						Send this line to an owner of the repository. They add it to <code>access: users:</code> in its
						<code>tartan.cue</code> and give you a role there.
					</p>
					<div :class="styles.line">
						<code>{{ accessLine(signedIn, oidc[0]) }}</code>
						<CopyButton :text="accessLine(signedIn, oidc[0])" label="Copy the line" />
					</div>
				</div>
			</template>

			<div :class="panel.divider" />
			<div :class="styles.heading">ATProto account</div>
			<template v-if="atproto">
				<div :class="panel.row" data-atproto-identity>
					<Avatar :name="atproto.handle ?? atproto.did" size="md" />
					<div :class="panel.main">
						<span :class="panel.primary">
							<strong>{{ linkedName }}</strong>
							<Badge v-if="atproto.status !== 'active'" tone="warning">{{ atproto.status }}</Badge>
						</span>
						<span :class="styles.mono"><Id :value="atproto.did" muted /></span>
					</div>
				</div>
				<div :class="panel.footer">
					<p :class="[panel.note, styles.code]">
						Commits you sign with <code>tt</code> are records in this account's repository. Unlinking keeps
						them, but the forge no longer counts this DID as you.
					</p>
					<Button size="sm" variant="danger" icon="logout" :loading="busy" data-unlink @click="unlink">Unlink</Button>
				</div>
			</template>
			<form v-else-if="canLink" method="post" action="/-/auth/atproto/link" data-link-form>
				<div :class="panel.body">
					<p :class="[panel.text, styles.code]">
						Link your Atmosphere account, such as a Bluesky handle, to sign commits and tags with
						<code>tt</code>. You approve the link at your own server; the forge never sees your password.
					</p>
					<Field label="Handle or DID" v-slot="f">
						<input
							:id="f.id"
							v-model="handle"
							name="handle"
							:class="field()"
							placeholder="alice.bsky.social"
							autocapitalize="off"
							autocomplete="off"
							spellcheck="false"
							required
						/>
					</Field>
					<input type="hidden" name="return_to" value="/-/settings" />
				</div>
				<div :class="panel.footer">
					<p :class="panel.note">You'll be sent to your server to approve the link.</p>
					<Button type="submit" variant="solid" size="sm" icon="link">Link</Button>
				</div>
			</form>
			<div v-else :class="panel.body">
				<p :class="panel.help">This forge is not set up to link ATProto accounts.</p>
			</div>
		</div>
	</SettingsSection>
</template>
