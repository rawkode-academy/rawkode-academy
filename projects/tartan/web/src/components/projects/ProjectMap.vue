<script setup lang="ts">
/** The Git push, root configuration and completed project map can arrive separately. */
import { computed, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { Badge, Button } from "../ds/index.ts";
import { shortSha, type Refs } from "../../lib/code.ts";
import { repoParams } from "../../lib/paths.ts";
import type { Resource } from "../../lib/resource.ts";
import type { ConfigStatus, ProjectInfo } from "../../lib/types.ts";

const props = defineProps<{
	org: string;
	repo: string;
	projects: ProjectInfo[] | undefined;
	config: Resource<ConfigStatus>;
	refs: Resource<Refs>;
}>();
const emit = defineEmits<{ refresh: [] }>();
const change = (sha: string) => ({ name: "change", params: { ...repoParams(props.org, props.repo), sha } });
const main = computed(() => {
	const head = props.refs.data.value?.head;
	return head?.name === "main" ? head.sha : undefined;
});
const config = computed(() => props.config.data.value);
const scan = computed(() => config.value?.projects);
const map = computed(() => scan.value?.mapCommit ?? props.projects?.[0]?.sha);
const pending = computed(() => config.value?.pending);
const awaitingPush = computed(() => Boolean(main.value && config.value && "projects" in config.value && main.value !== scan.value?.commit));
const checking = computed(() => Boolean(awaitingPush.value || pending.value || scan.value?.state === "pending"));
const issue = computed(() => {
	switch (scan.value?.state) {
		case "partial": return `${scan.value.problemCount} project ${scan.value.problemCount === 1 ? "problem" : "problems"}`;
		case "refused": return "Project discovery failed";
		case "blocked": return "Configuration refused";
		default: return null;
	}
});
const waiting = computed(() => {
	if (awaitingPush.value) return "Waiting for push events";
	if (pending.value?.waiting_on === "signature_check") return "Checking signatures";
	if (pending.value?.waiting_on === "signing_violation") return "Blocked by signing policy";
	return config.value?.applied?.commit === scan.value?.commit ? "Indexing cuenv projects" : "Evaluating configuration";
});
const verified = computed(() => main.value && (scan.value
	? scan.value.state === "ready" && scan.value.commit === main.value
	: main.value === map.value));
const visible = computed(() => checking.value || issue.value || (props.projects?.length ?? 0) > 0);
const refresh = () => {
	void props.config.reload({ quiet: true });
	void props.refs.reload({ quiet: true });
	emit("refresh");
};

// Poll only while a push is being processed. Back off and stop after two minutes.
// The cleanup also runs when navigating between repositories with the same component.
watch([() => props.org, () => props.repo, checking], ([, , active], _, cleanup) => {
	if (!active) return;
	let closed = false;
	const end = Date.now() + 120_000;
	let delay = 1500;
	let timer: ReturnType<typeof setTimeout>;
	const poll = async () => {
		if (!document.hidden) {
			await props.config.reload({ quiet: true });
			if (!closed && awaitingPush.value) await props.refs.reload({ quiet: true });
		}
		if (closed || Date.now() >= end) return;
		delay = Math.min(8000, delay * 1.5);
		timer = setTimeout(poll, delay);
	};
	timer = setTimeout(poll, delay);
	cleanup(() => { closed = true; clearTimeout(timer); });
}, { immediate: true });

// The project request can win the race with indexing even on a first visit.
let reloaded = "";
watch([scan, checking, () => props.projects], ([status, active, listing], previous) => {
	if (!status || active || !listing || !["ready", "partial"].includes(status.state)) return;
	const key = `${props.org}/${props.repo}@${status.commit}`;
	const mismatch = status.count !== listing.length || (listing.length > 0 && listing[0]?.sha !== status.mapCommit);
	if (reloaded !== key && (mismatch || previous[1])) {
		reloaded = key;
		emit("refresh");
	}
}, { immediate: true });

const styles = {
	row: css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2", mb: "3", color: "fg.muted", fontSize: "sm" }),
	sha: css({ fontFamily: "mono", color: "fg.default", _hover: { textDecoration: "underline" }, focusRing: "outside" }),
	link: css({ fontWeight: "medium", textDecoration: "underline", focusRing: "outside" }),
	problems: css({ flexBasis: "100%", overflowWrap: "anywhere", color: "fg.default", lineHeight: "relaxed" }),
};
</script>

<template>
	<div v-if="visible" :class="styles.row" data-testid="project-map" role="status">
		<span>Cuenv projects</span>
		<RouterLink v-if="map && projects?.length" :to="change(map)" :class="styles.sha" :title="map">{{ shortSha(map) }}</RouterLink>
		<Badge v-if="checking" tone="warning" dot>{{ waiting }}</Badge>
		<Badge v-else-if="issue" :tone="scan?.state === 'partial' ? 'warning' : 'danger'" dot>{{ issue }}</Badge>
		<Badge v-else-if="verified" tone="success" dot>{{ main === map ? 'Matches main' : 'Verified for main' }}</Badge>
		<Badge v-else-if="main && map && main !== map" tone="warning" dot>Different from main</Badge>
		<Badge v-else-if="config === undefined || refs.error.value || scan?.state === 'unknown'" tone="neutral">Status unavailable</Badge>
		<RouterLink v-if="main && main !== map" :to="change(main)" :class="styles.sha" :title="main">{{ shortSha(main) }}</RouterLink>
		<template v-if="checking || issue || !verified">
			<RouterLink :class="styles.link" :to="{ name: 'activity', params: repoParams(org, repo) }">View activity</RouterLink>
			<Button size="sm" variant="ghost" @click="refresh">Refresh status</Button>
		</template>
		<ul v-if="!checking && scan?.problems.length" :class="styles.problems">
			<li v-for="(problem, index) in scan.problems" :key="index">{{ problem }}</li>
		</ul>
	</div>
</template>
