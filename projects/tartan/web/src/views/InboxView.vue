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
import { segmented } from "styled-system/recipes";
import Button from "../components/ds/Button.vue";
import IconButton from "../components/ds/IconButton.vue";
import PersonDisplay from "../components/PersonDisplay.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import type { ActivityTone } from "../lib/activity.ts";
import { client } from "../lib/client.ts";
import { INBOX_PAGE, inboxRead } from "../lib/page-reads.ts";
import { explain, inbox, repoOf, reviewTarget, type Notification } from "../lib/notifications.ts";
import { repoLocation, repoParams } from "../lib/paths.ts";
import { settings } from "../lib/settings.ts";
import { useResource } from "../lib/resource.ts";
import { absoluteTime, relativeTime } from "../lib/time.ts";

const onlyUnread = ref(false);
const first = useResource((signal) => onlyUnread.value
	? client.notifications({ unread: true, n: INBOX_PAGE }, signal)
	: inboxRead.take(signal), [onlyUnread, () => settings.sandbox]);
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
		const page = await client.notifications({ unread: onlyUnread.value, before: last.n, n: INBOX_PAGE });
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
		const target = reviewTarget(item) ?? (where && line.sha
			? { name: "change", params: { ...repoParams(where.org, where.repo), sha: line.sha } }
			: where
				? { name: "activity", params: repoParams(where.org, where.repo) }
				: undefined);
		return { item, line, where, target };
	}),
);
const anyUnread = computed(() => items.value.some((item) => !item.read) || inbox.unread > 0);

// Static classes, so Panda extracts each one.

const toneTile: Record<ActivityTone, string> = {
	neutral: css({ color: "fg.muted", bg: "bg.subtle", borderColor: "border.default" }),
	success: css({ color: "success.fg", bg: "success.subtle", borderColor: "success.border" }),
	warning: css({ color: "warning.fg", bg: "warning.subtle", borderColor: "warning.border" }),
	danger: css({ color: "danger.fg", bg: "danger.subtle", borderColor: "danger.border" }),
};

const seg = segmented();
const styles = {
	head: css({ display: "flex", alignItems: "center", gap: "3", flexWrap: "wrap", mb: "4" }),
	spacer: css({ flex: 1 }),
	option: css({
		position: "relative",
		"&:has(input:checked)": { bg: "bg.surface", color: "fg.default", boxShadow: "0 0 0 1px token(colors.border.default)" },
		"&:has(input:focus-visible)": { outline: "2px solid token(colors.accent.solid)", outlineOffset: "1px" },
	}),
	radio: css({ position: "absolute", opacity: 0, inset: 0, m: 0, cursor: "pointer" }),
	list: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		overflow: "hidden",
	}),
	row: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: { base: "auto minmax(0, 1fr) auto", md: "auto minmax(0, 1fr) auto auto auto" },
		alignItems: "center",
		columnGap: { base: "3", md: "4" },
		rowGap: "1",
		pl: { base: "5", md: "6" },
		pr: { base: "3", md: "4" },
		py: "3",
		transitionProperty: "background-color",
		transitionDuration: "fast",
		_hover: { bg: "bg.hover" },
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
	}),
	dot: css({
		position: "absolute",
		left: { base: "2", md: "2.5" },
		top: "50%",
		w: "1.5",
		h: "1.5",
		mt: "-0.75",
		borderRadius: "xs",
		bg: "accent.solid",
	}),
	tile: css({
		display: "grid",
		placeItems: "center",
		w: "8",
		h: "8",
		borderRadius: "lg",
		borderWidth: "1px",
		flexShrink: 0,
	}),
	text: css({ minW: 0, display: "grid", gap: "0.5" }),
	sentence: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "baseline",
		columnGap: "1.5",
		color: "fg.muted",
		"[data-read=false] &": { color: "fg.default", fontWeight: "medium" },
	}),
	ref: css({
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.default",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.subtle",
		px: "1",
		borderRadius: "sm",
	}),
	where: css({
		fontSize: "sm",
		color: "fg.muted",
		display: "flex",
		gap: "1.5",
		flexWrap: "wrap",
		minW: 0,
		"& > * + *::before": { content: '"·"', mr: "1.5", color: "fg.subtle" },
	}),
	link: css({ color: "inherit", _hover: { color: "accent.fg", textDecoration: "underline" }, focusRing: "outside", borderRadius: "sm" }),
	repo: css({ color: "fg.muted", _hover: { color: "fg.default", textDecoration: "underline" } }),
	sha: css({ display: { base: "none", md: "inline-flex" } }),
	when: css({ fontSize: "sm", color: "fg.subtle", whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums", textAlign: "right" }),
	action: css({ display: { base: "none", md: "inline-flex" }, w: "7", justifyContent: "center" }),
	more: css({ display: "flex", justifyContent: "center", mt: "4" }),
	failure: css({ mt: "3" }),
};
</script>

<template>
	<PageHeader title="Inbox" description="What happened to your pushes, and where someone named you.">
		<template #actions>
			<div :class="seg.root" role="radiogroup" aria-label="Show">
				<label :class="[seg.item, styles.option]">
					<input v-model="onlyUnread" type="radio" name="inbox-filter" :value="false" :class="styles.radio" />
					All
				</label>
				<label :class="[seg.item, styles.option]">
					<input v-model="onlyUnread" type="radio" name="inbox-filter" :value="true" :class="styles.radio" data-testid="only-unread" />
					Unread
					<span v-if="inbox.unread > 0" :class="seg.count">{{ inbox.unread }}</span>
				</label>
			</div>
			<Button size="sm" icon="check" :disabled="!anyUnread" data-testid="mark-all-read" @click="markRead()">
				Mark all read
			</Button>
		</template>
	</PageHeader>
	<ProblemAlert v-if="first.error.value" :error="first.error.value" @retry="first.reload()" />
	<Skeleton v-else-if="!first.data.value" :rows="6" />
	<EmptyState
		v-else-if="rows.length === 0"
		icon="inbox"
		:title="onlyUnread ? 'Nothing unread' : 'No notifications yet'"
		description="You are told here when a signature check of your push fails, when a configuration you pushed is applied or refused, and when someone names you."
	/>
	<div v-else>
		<div :class="styles.list">
			<article
				v-for="{ item, line, where, target } in rows"
				:key="item.n"
				:class="styles.row"
				data-testid="notification"
				:data-reason="item.reason"
				:data-read="item.read"
			>
				<span v-if="!item.read" :class="styles.dot" aria-label="Unread" role="img" />
				<span :class="[styles.tile, toneTile[line.tone]]"><Icon :name="line.icon" :size="16" /></span>
				<div :class="styles.text">
					<span :class="styles.sentence" data-sentence>
						<PersonDisplay v-if="line.actor" :did="line.actor" />
						<RouterLink v-if="target" :to="target" :class="styles.link" @click="opened(item)">{{ line.text }}</RouterLink>
						<span v-else>{{ line.text }}</span>
						<span v-if="line.ref" :class="styles.ref">{{ line.ref }}</span>
					</span>
					<span v-if="line.detail || item.repo_path" :class="styles.where">
						<span v-if="item.repo_path">
							<RouterLink v-if="where" :to="repoLocation(where.org, where.repo)" :class="styles.repo">{{ item.repo_path }}</RouterLink>
							<span v-else>{{ item.repo_path }}</span>
						</span>
						<span v-if="line.detail">{{ line.detail }}</span>
					</span>
				</div>
				<span :class="styles.sha">
					<RouterLink v-if="line.sha && target" :to="target" title="Open this change" @click="opened(item)">
						<Id :value="line.sha" :chars="8" muted />
					</RouterLink>
					<Id v-else-if="line.sha" :value="line.sha" :chars="8" muted />
				</span>
				<span :class="styles.when" :title="absoluteTime(item.at_ms)">{{ relativeTime(item.at_ms) }}</span>
				<span :class="styles.action">
					<IconButton v-if="!item.read" icon="check" label="Mark as read" variant="ghost" size="xs" @click="markRead([item.n])" />
				</span>
			</article>
		</div>
		<ProblemAlert v-if="failure" :class="styles.failure" :error="failure" compact @retry="first.reload()" />
		<div v-if="more" :class="styles.more">
			<Button :loading="loadingMore" @click="older">Older notifications</Button>
		</div>
	</div>
</template>
