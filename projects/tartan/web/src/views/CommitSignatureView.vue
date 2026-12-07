<script setup lang="ts">
/**
 * One commit's signature (design D15): its status, the verified signer shown apart from the
 * claimed author and committer, the signature record (its `at://` URI and the repository
 * revision that proved it), the proof bundle and the result's annotations. Owners, and the
 * signer, may ask for an `unverifiable` result to be checked again.
 */
import { computed, ref, watchEffect } from "vue";
import { useRoute } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Button } from "../components/ds/index.ts";
import PersonDisplay from "../components/PersonDisplay.vue";
import SignatureBadge from "../components/SignatureBadge.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { signedIn } from "../lib/account.ts";
import { client } from "../lib/client.ts";
import { personLabel, requestPeople } from "../lib/people.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { settings } from "../lib/settings.ts";
import { canRecheck, labelDate, signatureLabel } from "../lib/signatures.ts";
import { absoluteTime } from "../lib/time.ts";
import { notify } from "../lib/toast.ts";
import type { GitPerson } from "../lib/types.ts";

const { org, repo } = useRepo();
const route = useRoute();
const sha = computed(() => String(route.params.sha));

const result = useResource(
	(signal) => client.commitSignature(org.value, repo.value, sha.value, signal),
	[org, repo, sha, () => settings.sandbox],
);
const stored = computed(() => {
	const value = result.data.value;
	return value && value.status !== "pending" ? value : null;
});
watchEffect(() => {
	const did = result.data.value?.did;
	if (did) requestPeople([did]);
});

const label = computed(() => (result.data.value ? signatureLabel(result.data.value, personLabel) : null));
const recheckable = computed(() =>
	result.data.value
		? canRecheck(result.data.value, signedIn.value ? { did: signedIn.value.did, owner: signedIn.value.owner } : null)
		: false
);
const person = (who: GitPerson | null | undefined) => (who ? `${who.name} <${who.email}>` : "—");
// A result without a stored row (a deferred object) may carry no annotations.
const annotations = computed(() => stored.value?.annotations ?? []);

const rechecking = ref(false);
const recheck = async () => {
	rechecking.value = true;
	try {
		await client.recheckSignature(org.value, repo.value, sha.value);
		notify("Queued to be checked again", "success");
		await result.reload();
	} catch (cause) {
		notify(cause instanceof Error ? cause.message : String(cause), "danger");
	} finally {
		rechecking.value = false;
	}
};

const cardStyles = card();
const styles = {
	head: css({ display: "flex", alignItems: "flex-end", justifyContent: "space-between", gap: "4", flexWrap: "wrap", mb: "6" }),
	heading: css({ display: "grid", gap: "1", minW: 0 }),
	title: css({ fontSize: { base: "xl", md: "2xl" }, fontWeight: "semibold", letterSpacing: "-0.015em" }),
	sha: css({ display: "flex", alignItems: "center", gap: "1.5", fontSize: "sm", color: "fg.subtle", minW: 0, "& [data-id]": { minW: 0 } }),
	page: css({ minW: 0 }),
	status: css({ display: "grid", gap: "2", px: { base: "4", sm: "5" }, py: "4", borderBottomWidth: "1px", borderColor: "border.subtle" }),
	detail: css({ fontSize: "md", color: "fg.muted" }),
	dl: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", sm: "max-content minmax(0, 1fr)" },
		fontSize: "md",
		"& dt": { color: "fg.muted", whiteSpace: "nowrap", pr: { sm: "10" }, px: { base: "4", sm: "5" }, pt: { base: "3", sm: "3" }, pb: { base: "0", sm: "3" } },
		"& dd": { px: { base: "4", sm: "5" }, pt: { base: "1", sm: "3" }, pb: "3", wordBreak: "break-word", color: "fg.default", minW: 0 },
		"& > dt:not(:first-child)": { borderTopWidth: "1px", borderColor: "border.subtle" },
		"& > dd:not(:nth-child(2))": { borderTopWidth: { base: "0", sm: "1px" }, borderColor: "border.subtle" },
	}),
	record: css({ display: "grid", gap: "1", "& [data-record-uri] [data-id]": { whiteSpace: "normal", wordBreak: "break-all", textAlign: "left" } }),
	recordNote: css({ fontSize: "sm", color: "fg.muted" }),
	notes: css({
		display: "grid",
		gap: "1",
		fontSize: "sm",
		color: "fg.muted",
		listStyle: "disc",
		pl: "9",
		pr: "5",
		py: "3",
		borderTopWidth: "1px",
		borderColor: "border.subtle",
	}),
	footer: css({
		display: "flex",
		gap: "2",
		flexWrap: "wrap",
		justifyContent: "flex-end",
		px: { base: "4", sm: "5" },
		py: "3",
		borderTopWidth: "1px",
		borderColor: "border.subtle",
		bg: "bg.subtle",
	}),
};
</script>

<template>
	<div :class="styles.page">
		<div :class="styles.head">
			<div :class="styles.heading">
				<h2 :class="styles.title">Commit signature</h2>
				<div :class="styles.sha"><Icon name="change" :size="13" /><Id :value="sha" muted /></div>
			</div>
		</div>
		<ProblemAlert v-if="result.error.value" :error="result.error.value" @retry="result.reload()" />
		<Skeleton v-else-if="!result.data.value" :rows="4" />
		<section v-else :class="cardStyles.root" aria-label="Signature">
			<div :class="styles.status">
				<div><SignatureBadge :result="result.data.value" /></div>
				<p v-if="label?.detail" :class="styles.detail" data-detail>{{ label.detail }}</p>
			</div>

			<dl v-if="stored" :class="styles.dl">
				<dt>Verified signer</dt>
				<dd>
					<PersonDisplay v-if="stored.status === 'verified' && stored.did" :did="stored.did" />
					<template v-else>—</template>
				</dd>
				<dt>Claimed author</dt>
				<dd>{{ person(stored.author) }}</dd>
				<dt>Claimed committer</dt>
				<dd>{{ person(stored.committer) }}</dd>
				<template v-if="stored.record_uri">
					<dt>Signature record</dt>
					<dd :class="styles.record">
						<span data-record-uri><Id :value="stored.record_uri" /></span>
						<div v-if="stored.record_rev && stored.verified_at && stored.did" :class="styles.recordNote">
							in {{ personLabel(stored.did) }}'s repository since
							<time :title="absoluteTime(stored.verified_at)">{{ labelDate(stored.verified_at) }}</time>
							(revision <Id :value="stored.record_rev" />)
						</div>
					</dd>
				</template>
			</dl>
			<dl v-else-if="result.data.value.status === 'pending'" :class="styles.dl">
				<dt>Attempts</dt>
				<dd>{{ result.data.value.attempts }}</dd>
				<template v-if="result.data.value.next_at">
					<dt>Next attempt</dt>
					<dd>{{ absoluteTime(result.data.value.next_at) }}</dd>
				</template>
			</dl>

			<ul v-if="annotations.length" :class="styles.notes" data-annotations>
				<li v-for="note in annotations" :key="note">{{ note }}</li>
			</ul>

			<div v-if="stored?.proof_url || recheckable" :class="styles.footer">
				<Button v-if="stored?.proof_url" :href="stored.proof_url" size="sm" icon="download" download>Download the proof</Button>
				<Button v-if="recheckable" size="sm" icon="refresh" :loading="rechecking" @click="recheck">Check again</Button>
			</div>
		</section>
	</div>
</template>
