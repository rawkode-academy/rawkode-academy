<script setup lang="ts">
/**
 * The caller's inbox: notifications newest first, unread ones marked. A notification says
 * what happened to the caller's push (a failed signature check, a configuration applied or
 * refused) or that an event names them, and links to the change or repository. Opening one
 * marks it read; "Mark all read" clears the rest.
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
import type { ActivityTone } from "../lib/activity.ts";
import { client } from "../lib/client.ts";
import { explain, inbox, repoOf, type Notification } from "../lib/notifications.ts";
import { repoLocation, repoParams } from "../lib/paths.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";

/** Notifications per page. */
const PAGE = 30;

const onlyUnread = ref(false);
const first = useResource((signal) => client.notifications({ unread: onlyUnread.value, n: PAGE }, signal), [onlyUnread]);
const items = ref<Notification[]>([]);
const more = ref(false);
const loadingMore = ref(false);
const failure = ref<unknown>();
watch(() => first.data.value, (page) => {
	items.value = page?.notifications ?? [];
	more.value = page?.more ?? false;
	if (page) inbox.unread = page.unread;
	failure.value = undefined;
});

const older = async () => {
	const last = items.value.at(-1);
	if (!last) return;
	loadingMore.value = true;
	try {
		const page = await client.notifications({ unread: onlyUnread.value, before: last.n, n: PAGE });
		items.value = [...items.value, ...page.notifications];
		more.value = page.more;
		inbox.unread = page.unread;
		failure.value = undefined;
	} catch (error) {
		failure.value = error;
	} finally {
		loadingMore.value = false;
	}
};

const markRead = async (ns?: number[]) => {
	try {
		const result = await client.markNotificationsRead(ns);
		inbox.unread = result.unread;
		const marked = ns ? new Set(ns) : undefined;
		items.value = items.value.map((item) => (!marked || marked.has(item.n) ? { ...item, read: true } : item));
		failure.value = undefined;
	} catch (error) {
		failure.value = error;
	}
};
const opened = (item: Notification) => {
	if (!item.read) void markRead([item.n]);
};

const rows = computed(() =>
	items.value.map((item) => {
		const where = repoOf(item);
		const line = explain(item);
		const target = where && line.sha
			? { name: "change", params: { ...repoParams(where.org, where.repo), sha: line.sha } }
			: where
				? { name: "activity", params: repoParams(where.org, where.repo) }
				: undefined;
		return { item, line, where, target };
	}),
);
const anyUnread = computed(() => items.value.some((item) => !item.read) || inbox.unread > 0);

// Static classes, so Panda extracts each one.
const toneClass: Record<ActivityTone, string> = {
	neutral: css({ color: "fg.muted" }),
	success: css({ color: "success.fg" }),
	warning: css({ color: "warning.fg" }),
	danger: css({ color: "danger.fg" }),
};

const cardStyles = card();
const styles = {
	head: css({ display: "flex", alignItems: "center", gap: "3", flexWrap: "wrap", mb: "4" }),
	title: css({ fontSize: "2xl", fontWeight: "semibold", display: "flex", alignItems: "center", gap: "2" }),
	spacer: css({ flex: 1 }),
	toggle: css({ display: "inline-flex", alignItems: "center", gap: "2", fontSize: "sm", color: "fg.muted" }),
	row: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr) auto auto",
		alignItems: "center",
		gap: "3",
		px: "4",
		py: "3",
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
	}),
	unread: css({ bg: "accent.subtle/40", "& [data-sentence]": { fontWeight: "medium" } }),
	icon: css({ display: "flex" }),
	text: css({ minW: 0, display: "grid", gap: "0.5" }),
	sentence: css({ display: "flex", flexWrap: "wrap", alignItems: "baseline", gap: "1.5" }),
	ref: css({ fontFamily: "mono", fontSize: "sm", color: "accent.fg" }),
	where: css({ fontSize: "sm", color: "fg.muted", display: "flex", gap: "2", flexWrap: "wrap" }),
	link: css({ color: "accent.fg", _hover: { textDecoration: "underline" } }),
	when: css({ fontSize: "sm", color: "fg.muted", whiteSpace: "nowrap" }),
	more: css({ display: "flex", justifyContent: "center", mt: "4" }),
};
</script>

<template>
	<div :class="styles.head">
		<h1 :class="styles.title"><Icon name="inbox" :size="22" /> Inbox</h1>
		<span :class="styles.spacer" />
		<label :class="styles.toggle">
			<input v-model="onlyUnread" type="checkbox" data-testid="only-unread" /> Unread only
		</label>
		<button
			type="button"
			:class="button({ variant: 'outline', size: 'sm' })"
			:disabled="!anyUnread"
			data-testid="mark-all-read"
			@click="markRead()"
		>
			<Icon name="check" :size="14" /> Mark all read
		</button>
	</div>
	<ProblemAlert v-if="first.error.value" :error="first.error.value" @retry="first.reload()" />
	<Skeleton v-else-if="!first.data.value" :rows="6" />
	<EmptyState
		v-else-if="rows.length === 0"
		icon="inbox"
		:title="onlyUnread ? 'Nothing unread' : 'No notifications yet'"
		description="You are told here when a signature check of your push fails, when a configuration you pushed is applied or refused, and when someone names you."
	/>
	<div v-else>
		<div :class="cardStyles.root">
			<article
				v-for="{ item, line, where, target } in rows"
				:key="item.n"
				:class="[styles.row, !item.read && styles.unread]"
				data-testid="notification"
				:data-reason="item.reason"
				:data-read="item.read"
			>
				<span :class="[styles.icon, toneClass[line.tone]]"><Icon :name="line.icon" :size="16" /></span>
				<div :class="styles.text">
					<span :class="styles.sentence" data-sentence>
						<PersonDisplay v-if="line.actor" :did="line.actor" />
						<RouterLink v-if="target" :to="target" :class="styles.link" @click="opened(item)">{{ line.text }}</RouterLink>
						<span v-else>{{ line.text }}</span>
						<span v-if="line.ref" :class="styles.ref">{{ line.ref }}</span>
					</span>
					<span v-if="line.detail" :class="styles.where">{{ line.detail }}</span>
					<span v-if="item.repo_path" :class="styles.where">
						<RouterLink v-if="where" :to="repoLocation(where.org, where.repo)" :class="styles.link">{{ item.repo_path }}</RouterLink>
						<span v-else>{{ item.repo_path }}</span>
					</span>
				</div>
				<RouterLink v-if="line.sha && target" :to="target" title="Open this change" @click="opened(item)">
					<Id :value="line.sha" :chars="8" muted />
				</RouterLink>
				<Id v-else-if="line.sha" :value="line.sha" :chars="8" muted />
				<span v-else />
				<span :class="styles.when" :title="absoluteTime(item.at_ms)">{{ relativeTime(item.at_ms) }}</span>
			</article>
		</div>
		<ProblemAlert v-if="failure" :error="failure" compact @retry="first.reload()" />
		<div v-if="more" :class="styles.more">
			<button type="button" :class="button({ variant: 'outline' })" :disabled="loadingMore" @click="older">
				{{ loadingMore ? "Loading…" : "Older notifications" }}
			</button>
		</div>
	</div>
</template>
