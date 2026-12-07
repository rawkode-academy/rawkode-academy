<script setup lang="ts">
/**
 * A repository's activity, newest first and grouped by day: pushes and branch changes,
 * signature checks and configuration changes, from the repository's event log. Older events
 * load a page at a time.
 */
import { computed, ref, watch } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { button, card } from "styled-system/recipes";
import PersonDisplay from "../components/PersonDisplay.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { describe, shown, type ActivityEvent, type ActivityTone } from "../lib/activity.ts";
import { client } from "../lib/client.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";
import { repoParams } from "../lib/paths.ts";

/** Events per page. */
const PAGE = 30;

const { org, repo } = useRepo();

const first = useResource((signal) => client.activity(org.value, repo.value, { n: PAGE }, signal), [org, repo]);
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
		const page = await client.activity(org.value, repo.value, { before: last.seq, n: PAGE });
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
	neutral: css({ color: "fg.muted" }),
	success: css({ color: "success.fg" }),
	warning: css({ color: "warning.fg" }),
	danger: css({ color: "danger.fg" }),
};

const cardStyles = card();
const styles = {
	day: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "sm", fontWeight: "semibold", color: "fg.muted", mt: "5", mb: "2" }),
	row: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr) auto auto",
		alignItems: "center",
		gap: "3",
		px: "4",
		py: "2.5",
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
	}),
	icon: css({ display: "flex" }),
	text: css({ minW: 0, display: "grid", gap: "0.5" }),
	sentence: css({ display: "flex", flexWrap: "wrap", alignItems: "baseline", gap: "1.5" }),
	ref: css({ fontFamily: "mono", fontSize: "sm", color: "accent.fg", _hover: { textDecoration: "underline" } }),
	detail: css({ fontSize: "sm", color: "fg.muted" }),
	when: css({ fontSize: "sm", color: "fg.muted", whiteSpace: "nowrap" }),
	more: css({ display: "flex", justifyContent: "center", mt: "4" }),
};
</script>

<template>
	<ProblemAlert v-if="first.error.value" :error="first.error.value" @retry="first.reload()" />
	<Skeleton v-else-if="!first.data.value" :rows="8" />
	<EmptyState
		v-else-if="groups.length === 0"
		icon="history"
		title="No activity yet"
		description="Pushes, signature checks and configuration changes appear here."
	/>
	<div v-else>
		<section v-for="group in groups" :key="group.day" :aria-label="group.day">
			<h2 :class="styles.day"><Icon name="history" :size="14" /> {{ group.day }}</h2>
			<div :class="cardStyles.root">
				<article v-for="{ event, line } in group.lines" :key="event.id" :class="styles.row" data-testid="activity-row" :data-type="event.type">
					<span :class="[styles.icon, toneClass[line.tone]]"><Icon :name="line.icon" :size="16" /></span>
					<div :class="styles.text">
						<span :class="styles.sentence">
							<PersonDisplay v-if="line.actor" :did="line.actor" />
							<span>{{ line.text }}</span>
							<RouterLink v-if="line.ref && !line.gone" :to="refLink(line.ref)" :class="styles.ref">{{ line.ref }}</RouterLink>
							<span v-else-if="line.ref" :class="styles.ref">{{ line.ref }}</span>
						</span>
						<span v-if="line.detail" :class="styles.detail">{{ line.detail }}</span>
					</div>
					<RouterLink v-if="line.sha" :to="changeLink(line.sha)" title="Open this change"><Id :value="line.sha" :chars="8" muted /></RouterLink>
					<span v-else />
					<span :class="styles.when" :title="absoluteTime(event.at_ms)">{{ relativeTime(event.at_ms) }}</span>
				</article>
			</div>
		</section>
		<ProblemAlert v-if="moreError" :error="moreError" compact @retry="older" />
		<div v-if="more" :class="styles.more">
			<button type="button" :class="button({ variant: 'outline' })" :disabled="loadingMore" @click="older">
				{{ loadingMore ? "Loading…" : "Older activity" }}
			</button>
		</div>
	</div>
</template>
