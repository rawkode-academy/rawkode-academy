<script setup lang="ts">
import ActivityWeave from "../components/ActivityWeave.vue";
import WorkSide from "../components/WorkSide.vue";
/**
 * A repository's activity, newest first and grouped by day: pushes and branch changes,
 * signature checks and configuration changes, from the repository's event log. Older events
 * load a page at a time.
 */
import { computed, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Button, EmptyState, Icon, Skeleton } from "../components/ds/index.ts";
import PersonDisplay from "../components/PersonDisplay.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { describe, shown, type ActivityEvent, type ActivityTone } from "../lib/activity.ts";
import { client } from "../lib/client.ts";
import { ACTIVITY_PAGE, activityRead } from "../lib/page-reads.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";
import { repoParams } from "../lib/paths.ts";

const { org, repo } = useRepo();

const first = useResource((signal) => activityRead.take(signal, org.value, repo.value), [org, repo]);
const events = ref<ActivityEvent[]>([]);
const more = ref(false);
const loadingMore = ref(false);
const moreError = ref<unknown>();
watch(() => first.data.value, (page) => {
	events.value = page?.events ?? [];
	more.value = page?.more ?? false;
	moreError.value = undefined;
});

const older = async () => {
	const last = events.value.at(-1);
	if (!last) return;
	loadingMore.value = true;
	try {
		const page = await client.activity(org.value, repo.value, { before: last.seq, n: ACTIVITY_PAGE });
		events.value = [...events.value, ...page.events];
		more.value = page.more;
		moreError.value = undefined;
	} catch (error) {
		moreError.value = error;
	} finally {
		loadingMore.value = false;
	}
};

const dayOf = (ms: number) =>
	new Date(ms).toLocaleDateString(undefined, { weekday: "short", year: "numeric", month: "short", day: "numeric" });
const groups = computed(() => {
	const out: { day: string; lines: { event: ActivityEvent; line: ReturnType<typeof describe> }[] }[] = [];
	for (const event of events.value.filter(shown)) {
		const day = dayOf(event.at_ms);
		const line = describe(event);
		const last = out.at(-1);
		if (last?.day === day) last.lines.push({ event, line });
		else out.push({ day, lines: [{ event, line }] });
	}
	return out;
});

const changeLink = (sha: string) => ({ name: "change", params: { ...repoParams(org.value, repo.value), sha } });
const refLink = (ref: string) => ({ name: "changes", params: { ...repoParams(org.value, repo.value) }, query: { ref } });

// Static classes, so Panda extracts each one.
const toneClass: Record<ActivityTone, string> = {
	neutral: css({ color: "fg.muted", bg: "bg.subtle" }),
	success: css({ color: "success.fg", bg: "success.subtle" }),
	warning: css({ color: "warning.fg", bg: "warning.subtle" }),
	danger: css({ color: "danger.fg", bg: "danger.subtle" }),
};

const cardStyles = card();
const styles = {
	day: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: { base: "4", sm: "5" },
		h: "9",
		fontSize: "sm",
		fontWeight: "medium",
		color: "fg.muted",
		bg: "bg.subtle",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		"section + section &": { borderTopWidth: "1px", borderTopColor: "border.default" },
		"& svg": { color: "fg.subtle" },
	}),
	row: css({
		display: "grid",
		gridTemplateColumns: { base: "auto minmax(0, 1fr) auto", sm: "auto minmax(0, 1fr) auto auto" },
		alignItems: "center",
		columnGap: "3",
		px: { base: "4", sm: "5" },
		minH: "12",
		py: "2",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		_hover: { bg: "bg.hover" },
	}),
	icon: css({ display: "grid", placeItems: "center", w: "7", h: "7", borderRadius: "full", flexShrink: 0 }),
	text: css({ minW: 0, display: "grid", gap: "0.5" }),
	sentence: css({ display: "flex", flexWrap: "wrap", alignItems: "baseline", columnGap: "1.5", fontSize: "md", color: "fg.default", "& [data-person]": { fontWeight: "medium" } }),
	ref: css({
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.default",
		bg: "bg.subtle",
		px: "1",
		borderRadius: "sm",
		borderWidth: "1px",
		borderColor: "border.subtle",
	}),
	refLink: css({ _hover: { color: "accent.fg", borderColor: "accent.border" } }),
	detail: css({ fontSize: "sm", color: "fg.muted" }),
	sha: css({ display: { base: "none", sm: "block" }, fontSize: "sm", "& [data-id]": { maxW: "none" } }),
	when: css({ fontSize: "sm", color: "fg.subtle", whiteSpace: "nowrap", textAlign: "right", minW: { sm: "24" } }),
	more: css({ display: "flex", justifyContent: "center", mt: "4" }),
};
</script>

<template>
	<WorkSide v-if="events.length" title="Activity">
		<ActivityWeave :timestamps="events.map((event) => event.at_ms)" noun="events" />
	</WorkSide>
	<ProblemAlert v-if="first.error.value" :error="first.error.value" @retry="first.reload()" />
	<Skeleton v-else-if="!first.data.value" :rows="8" />
	<EmptyState
		v-else-if="groups.length === 0"
		icon="history"
		title="No activity yet"
		description="Pushes, signature checks and configuration changes appear here."
	/>
	<div v-else>
		<div :class="cardStyles.root">
			<section v-for="group in groups" :key="group.day" :aria-label="group.day">
				<h2 :class="styles.day"><Icon name="calendar" :size="13" /> {{ group.day }}</h2>
				<article v-for="{ event, line } in group.lines" :key="event.id" :class="styles.row" data-testid="activity-row" :data-type="event.type">
					<span :class="[styles.icon, toneClass[line.tone]]"><Icon :name="line.icon" :size="14" /></span>
					<div :class="styles.text">
						<span :class="styles.sentence">
							<PersonDisplay v-if="line.actor" :did="line.actor" />
							<span>{{ line.text }}</span>
							<RouterLink v-if="line.ref && !line.gone" :to="refLink(line.ref)" :class="[styles.ref, styles.refLink]">{{ line.ref }}</RouterLink>
							<span v-else-if="line.ref" :class="styles.ref">{{ line.ref }}</span>
						</span>
						<span v-if="line.detail" :class="styles.detail">{{ line.detail }}</span>
					</div>
					<RouterLink v-if="line.sha" :to="changeLink(line.sha)" :class="styles.sha" title="Open this change"><Id :value="line.sha" :chars="7" bare muted /></RouterLink>
					<span v-else :class="styles.sha" />
					<span :class="styles.when" :title="absoluteTime(event.at_ms)">{{ relativeTime(event.at_ms) }}</span>
				</article>
			</section>
		</div>
		<ProblemAlert v-if="moreError" :error="moreError" compact @retry="older" />
		<div v-if="more" :class="styles.more">
			<Button :loading="loadingMore" icon="arrow-down" @click="older">
				{{ loadingMore ? "Loading…" : "Older activity" }}
			</Button>
		</div>
	</div>
</template>
