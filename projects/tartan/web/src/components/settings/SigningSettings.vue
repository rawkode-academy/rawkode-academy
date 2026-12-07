<script setup lang="ts">
/**
 * How to sign commits with `tt` (design D15, *Settings*), with this forge's address and the
 * DID of the person's linked ATProto account filled in. Signatures are records in the person's own ATProto repository, so
 * there is nothing to manage on the forge: no keys are stored or listed.
 */
import { computed } from "vue";
import { css } from "styled-system/css";
import { stepNumber } from "styled-system/recipes";
import { Alert } from "../ds";
import { signedIn } from "../../lib/account.ts";
import CodeBlock from "../ui/CodeBlock.vue";
import { panel } from "./panel.ts";
import SettingsSection from "./SettingsSection.vue";

const forge = computed(() => globalThis.location?.origin ?? "https://forge.example");
const did = computed(() => signedIn.value?.did ?? "<your DID>");
const linked = computed(() => !!signedIn.value?.did);

const login = computed(() => `tt login --forge ${forge.value}`);
const setup = "tt sign --setup --global";
const writes = computed(() =>
	[
		"gpg.format=x509",
		"gpg.x509.program=tt",
		`user.signingKey=${did.value}`,
		"commit.gpgSign=true",
		"tag.gpgSign=true",
	].join("\n")
);
const hook = "# in each repository where you push work signed offline\ntt sign --setup --hook\n# or, before pushing\ntt sign --flush";
const revoke = "tt sign revoke <commit>";

const styles = {
	steps: css({ display: "grid", gap: "6", listStyle: "none" }),
	step: css({ display: "grid", gridTemplateColumns: "auto minmax(0, 1fr)", columnGap: "3", rowGap: "2" }),
	number: css({ mt: "0.5" }),
	content: css({ display: "grid", gap: "2", minW: 0 }),
	head: css({ fontWeight: "semibold", fontSize: "md", color: "fg.default" }),
	code: css({ "& code": { fontSize: "xs" } }),
};
</script>

<template>
	<SettingsSection
		id="signing-title"
		title="Signing"
		description="Sign commits and tags with tt. Signatures live in your own ATProto repository, so there are no keys to manage here."
	>
		<div :class="panel.root" data-signing>
			<div :class="panel.body">
				<p :class="[panel.text, styles.code]">
					Each signature is a record in your own ATProto repository that the commit refers to. The forge
					stores and lists no keys.
				</p>
				<Alert v-if="!linked" tone="info" data-link-first>
					Link your ATProto account under Account first: signatures are made as its DID.
				</Alert>
				<ol :class="styles.steps">
					<li :class="styles.step">
						<span :class="[stepNumber(), styles.number]">1</span>
						<div :class="styles.content">
							<div :class="[styles.head, styles.code]">Install <code>tt</code> (a single binary) and sign in to this forge</div>
							<CodeBlock language="shell" :code="login" />
							<p :class="[panel.help, styles.code]">
								<code>tt login</code> also signs <code>tt</code> in to your PDS for signing, as {{ did }}.
							</p>
						</div>
					</li>
					<li :class="styles.step">
						<span :class="[stepNumber(), styles.number]">2</span>
						<div :class="styles.content">
							<div :class="[styles.head, styles.code]">Make Git sign with <code>tt</code> (on a personal machine)</div>
							<CodeBlock language="shell" :code="setup" />
							<p :class="panel.help">It sets, in your global Git configuration:</p>
							<CodeBlock :code="writes" />
							<p :class="[panel.help, styles.code]">
								<code>gpg.x509.program</code> may be <code>tt</code>'s absolute path instead.
							</p>
						</div>
					</li>
					<li :class="styles.step">
						<span :class="[stepNumber(), styles.number]">3</span>
						<div :class="styles.content">
							<div :class="styles.head">Publish signatures made offline</div>
							<CodeBlock language="shell" :code="hook" />
							<p :class="[panel.help, styles.code]">
								<code>--global</code> cannot install the per-repository <code>pre-push</code> hook that publishes queued
								signature records.
							</p>
						</div>
					</li>
				</ol>
			</div>
			<div :class="panel.footer">
				<div :class="styles.content" style="flex: 1">
					<div :class="styles.head">Withdraw a signature</div>
					<CodeBlock language="shell" :code="revoke" />
				</div>
			</div>
		</div>
	</SettingsSection>
</template>
