<script lang="ts">
import type { Resource } from "../lib/resource.ts";
import type { ConfigStatus, RefSignature } from "../lib/types.ts";

/** The branch signatures and configuration status, loaded once for every part that shows them. */
export interface SignatureSources {
	branches: Resource<RefSignature[]>;
	config: Resource<ConfigStatus>;
}
</script>

<script setup lang="ts">
/**
 * A repository's branches and their signatures (design D15, *Repository overview*): a badge
 * per branch head, a notice per branch the signing rule covers that does not comply, and a
 * notice while a configuration pushed to `main` waits for its signature check. In a violation,
 * commits whose signer the rule does not allow are listed first and the rest are counted.
 *
 * `part` shows only the notices or only the branches, so a page can place them apart; pass the
 * same `sources` to both so they load once.
 */
import { computed, watchEffect } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { ApiError } from "../lib/api.ts";
import { client } from "../lib/client.ts";
import { personLabel, requestPeople } from "../lib/people.ts";
import { useResource } from "../lib/resource.ts";
import { settings } from "../lib/settings.ts";
import type { SigningViolation } from "../lib/types.ts";
import { Icon } from "./ds/index.ts";
import Id from "./ui/Id.vue";
import ProblemAlert from "./ui/ProblemAlert.vue";
import SignatureBadge from "./SignatureBadge.vue";
import { repoParams } from "../lib/paths.ts";

const props = defineProps<{ org: string; repo: string; part?: "notices" | "branches"; sources?: SignatureSources }>();

const own = (): SignatureSources => {
	const watched = [() => props.org, () => props.repo, () => settings.sandbox];
	return {
		branches: useResource((signal) => client.branchSignatures(props.org, props.repo, signal), watched),
		config: useResource((signal) => client.configStatus(props.org, props.repo, signal), watched),
	};
};
const { branches, config } = props.sources ?? own();

watchEffect(() => {
	const dids = (branches.data.value ?? []).flatMap((b) => [b.did, ...b.violations.map((v) => v.did)]);
	requestPeople(dids.filter((d): d is string => !!d));
});

const showNotices = computed(() => props.part !== "branches");
const showBranches = computed(() => props.part !== "notices");

const branchName = (ref: string) => ref.replace(/^refs\/heads\//, "");
const failing = computed(() => (branches.data.value ?? []).filter((b) => b.covered && b.compliant === false));

/** How many violations a notice lists when no signer is disallowed. */
const SHOWN = 5;
/**
 * The commits whose signer the rule does not allow; the rest are counted, not listed. The
 * branch listing carries only the first few violations, disallowed ones first, and their total
 * in `violations_count`.
 */
const listed = (branch: RefSignature): { shown: SigningViolation[]; more: number } => {
	const disallowed = branch.violations.filter((v) => !v.allowed);
	const shown = (disallowed.length > 0 ? disallowed : branch.violations).slice(0, SHOWN);
	return { shown, more: (branch.violations_count ?? branch.violations.length) - shown.length };
};

const waiting = computed(() => config.data.value?.pending?.waiting_on === "signature_check" ? config.data.value.pending : null);
/** A forge without the signature routes answers 404: then there is nothing to show. */
const missing = (error: unknown) => error instanceof ApiError && error.status === 404;
const listedBranches = computed(
	() => !(branches.error.value && missing(branches.error.value)) && (branches.error.value || (branches.data.value?.length ?? 0) > 0),
);

const styles = {
	notice: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr)",
		gap: "3",
		alignItems: "start",
		px: "4",
		py: "3",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		fontSize: "md",
	}),
	noticeIcon: css({
		display: "grid",
		placeItems: "center",
		w: "7",
		h: "7",
		borderRadius: "md",
		bg: "danger.subtle",
		color: "danger.fg",
	}),
	infoIcon: css({ bg: "info.subtle", color: "info.fg" }),
	noticeBody: css({ display: "grid", gap: "1", minW: 0, pt: "0.5" }),
	noticeHead: css({ fontWeight: "semibold", color: "fg.default", "& code": { fontFamily: "mono", fontSize: "sm", fontWeight: "semibold" } }),
	noticeText: css({ color: "fg.muted", fontSize: "sm", "& code": { fontFamily: "mono" } }),
	violations: css({ display: "grid", gap: "0.5", color: "fg.muted", fontSize: "sm" }),
	more: css({ color: "fg.subtle", fontSize: "sm" }),
	section: css({ display: "grid", gap: "1" }),
	title: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "md", fontWeight: "semibold", color: "fg.default", mb: "1" }),
	count: css({ color: "fg.subtle", fontWeight: "normal", fontSize: "sm", fontVariantNumeric: "tabular-nums" }),
	list: css({ display: "grid" }),
	item: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr) auto",
		alignItems: "center",
		columnGap: "2",
		rowGap: "1",
		py: "2",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
	}),
	branchIcon: css({ color: "fg.subtle" }),
	ref: css({ fontFamily: "mono", fontSize: "sm", fontWeight: "medium", color: "fg.default", minW: 0, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }),
	link: css({ fontSize: "sm", color: "fg.subtle", _hover: { color: "accent.fg" } }),
	badge: css({ gridColumn: "2 / -1", minW: 0 }),
};
</script>

<template>
	<template v-if="showNotices">
		<div v-if="waiting" :class="styles.notice" role="status" data-config-waiting>
			<span :class="[styles.noticeIcon, styles.infoIcon]"><Icon name="signature" :size="15" /></span>
			<div :class="styles.noticeBody">
				<div :class="styles.noticeHead">A configuration waits for its signature check</div>
				<div :class="styles.noticeText">
					The configuration pushed to <code>main</code> in <Id :value="waiting.commit" :chars="12" />
					is applied once its signatures are checked.
				</div>
			</div>
		</div>
		<div v-for="branch in failing" :key="branch.ref" :class="styles.notice" role="alert" data-violation>
			<span :class="styles.noticeIcon"><Icon name="alert" :size="15" /></span>
			<div :class="styles.noticeBody">
				<div :class="styles.noticeHead">
					<code>{{ branchName(branch.ref) }}</code> does not comply with the signing rule
				</div>
				<ul :class="styles.violations">
					<li v-for="v in listed(branch).shown" :key="v.oid">
						<Id :value="v.oid" :chars="12" muted />: {{ v.problem }}
						<template v-if="v.did"> ({{ personLabel(v.did) }})</template>
					</li>
				</ul>
				<div v-if="listed(branch).more > 0" :class="styles.more" data-violation-more>and {{ listed(branch).more }} more</div>
			</div>
		</div>
	</template>
	<section v-if="showBranches && listedBranches" :class="styles.section" aria-labelledby="branches-title">
		<h2 id="branches-title" :class="styles.title">
			Branches <span v-if="branches.data.value?.length" :class="styles.count" data-numeric>{{ branches.data.value.length }}</span>
		</h2>
		<ProblemAlert v-if="branches.error.value" :error="branches.error.value" compact @retry="branches.reload()" />
		<ul v-else :class="styles.list" role="list" data-branches>
			<li v-for="branch in branches.data.value" :key="branch.ref" :class="styles.item">
				<Icon name="branch" :size="14" :class="styles.branchIcon" />
				<span :class="styles.ref" :title="branchName(branch.ref)">{{ branchName(branch.ref) }}</span>
				<RouterLink
					:to="{ name: 'commit-signature', params: { ...repoParams(props.org, props.repo), sha: branch.oid } }"
					:class="styles.link"
					:title="`The signature of ${branch.oid}`"
				><Id :value="branch.oid" bare :chars="7" :copy="false" muted /></RouterLink>
				<span :class="styles.badge"><SignatureBadge :result="branch" /></span>
			</li>
		</ul>
	</section>
</template>
