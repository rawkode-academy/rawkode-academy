<script setup lang="ts">
/** Compare the project snapshot with the branch Tartan actually evaluates. */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { Badge } from "../ds/index.ts";
import { client } from "../../lib/client.ts";
import { repoParams } from "../../lib/paths.ts";
import { useResource } from "../../lib/resource.ts";
import { shortSha } from "../../lib/code.ts";

const props = defineProps<{ org: string; repo: string; sha: string }>();
const sources = [() => props.org, () => props.repo, () => props.sha];
const status = useResource((signal) => client.configStatus(props.org, props.repo, signal), sources);
const refs = useResource((signal) => client.code.refs(props.org, props.repo, signal), sources);
const change = (sha: string) => ({ name: "change", params: { ...repoParams(props.org, props.repo), sha } });
const main = computed(() => {
	const head = refs.data.value?.head;
	return head?.name === "main" ? head.sha : undefined;
});
const pending = computed(() => status.data.value?.pending);
const waiting = {
	signature_check: "Checking signatures",
	signing_violation: "Blocked by signing policy",
	evaluation: "Evaluating configuration",
};
const styles = {
	row: css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2", mb: "3", color: "fg.muted", fontSize: "sm" }),
	sha: css({ fontFamily: "mono", color: "fg.default", _hover: { textDecoration: "underline" }, focusRing: "outside" }),
	link: css({ fontWeight: "medium", textDecoration: "underline", focusRing: "outside" }),
};
</script>

<template>
	<div :class="styles.row" data-testid="project-map">
		<span>Project map</span>
		<RouterLink :to="change(sha)" :class="styles.sha" :title="sha">{{ shortSha(sha) }}</RouterLink>
		<template v-if="pending">
			<Badge :tone="pending.waiting_on === 'signing_violation' ? 'danger' : 'warning'" dot>{{ waiting[pending.waiting_on] }}</Badge>
			<RouterLink :to="change(pending.commit)" :class="styles.sha">{{ shortSha(pending.commit) }}</RouterLink>
		</template>
		<Badge v-else-if="main === sha" tone="success" dot>Matches main</Badge>
		<template v-else-if="main">
			<Badge tone="warning" dot>Different from main</Badge>
			<RouterLink :to="change(main)" :class="styles.sha">{{ shortSha(main) }}</RouterLink>
		</template>
		<Badge v-else-if="status.error.value || refs.error.value" tone="neutral">Status unavailable</Badge>
		<RouterLink v-if="pending || (main && main !== sha)" :class="styles.link"
			:to="{ name: 'activity', params: repoParams(org, repo) }">View activity</RouterLink>
	</div>
</template>
