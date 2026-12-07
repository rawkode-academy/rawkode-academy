<script setup lang="ts">
/**
 * A `timeline`: entries in the order given, joined by a thread. An event is one quiet line
 * (its icon, who, what, when); a comment is the actor's avatar beside a bubble headed by who
 * and when, with its body.
 */
import { css } from "styled-system/css";
import { iconFor } from "../../lib/icons.ts";
import { personLabel } from "../../lib/people.ts";
import { isTone, type NodeOf, type PersonRef } from "../../lib/tartan-ui.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import { Avatar } from "../ds";
import PersonDisplay from "../PersonDisplay.vue";
import Icon from "../ui/Icon.vue";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"timeline"> }>();

const idOf = (actor: PersonRef | undefined): string => actor?.account ?? actor?.did ?? "";

const styles = {
	list: css({ display: "grid", gap: "0", position: "relative" }),
	item: css({
		position: "relative",
		display: "grid",
		gridTemplateColumns: "2rem minmax(0, 1fr)",
		columnGap: "3",
		pb: "4",
		// The thread joining the entries, behind their markers.
		"&:not(:last-child)::before": {
			content: '""',
			position: "absolute",
			left: "calc(1rem - 1px)",
			top: "0",
			bottom: "0",
			w: "2px",
			bg: "border.subtle",
		},
	}),
	marker: css({
		position: "relative",
		zIndex: 1,
		display: "grid",
		placeItems: "center",
		justifySelf: "center",
		w: "6",
		h: "6",
		mt: "0.5",
		borderRadius: "full",
		bg: "bg.subtle",
		color: "fg.muted",
		boxShadow: "0 0 0 3px token(colors.bg.canvas)",
		"&[data-tone=success]": { bg: "success.subtle", color: "success.fg" },
		"&[data-tone=danger]": { bg: "danger.subtle", color: "danger.fg" },
		"&[data-tone=warning]": { bg: "warning.subtle", color: "warning.fg" },
		"&[data-tone=info]": { bg: "info.subtle", color: "info.fg" },
	}),
	avatar: css({ position: "relative", zIndex: 1, justifySelf: "center", boxShadow: "0 0 0 3px token(colors.bg.canvas)", borderRadius: "full" }),
	event: css({ display: "flex", flexWrap: "wrap", alignItems: "baseline", gap: "1.5", fontSize: "md", color: "fg.muted", pt: "1" }),
	time: css({ fontSize: "sm", color: "fg.subtle", whiteSpace: "nowrap" }),
	bubble: css({
		minW: 0,
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
	}),
	bubbleHead: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "baseline",
		gap: "1.5",
		px: "3.5",
		py: "2",
		fontSize: "md",
		color: "fg.muted",
		bg: "bg.subtle",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
	}),
	bubbleBody: css({ px: "3.5", py: "3" }),
	eventBody: css({ gridColumn: "2", mt: "1.5" }),
};
</script>

<template>
	<ol :class="styles.list">
		<li
			v-for="(item, index) in props.node.items"
			:key="index"
			:class="styles.item"
			:data-variant="item.variant ?? 'event'"
		>
			<template v-if="item.variant === 'comment'">
				<span :class="styles.avatar">
					<Avatar :name="item.actor ? personLabel(idOf(item.actor)) : '?'" size="md" />
				</span>
				<article :class="styles.bubble">
					<header :class="styles.bubbleHead">
						<PersonDisplay v-if="item.actor" :node="{ t: 'person', ...item.actor }" />
						<span>{{ item.text }}</span>
						<time :class="styles.time" :datetime="new Date(item.time).toISOString()" :title="absoluteTime(item.time)">
							{{ relativeTime(item.time) }}
						</time>
					</header>
					<div v-if="item.body" :class="styles.bubbleBody"><UiNodeView :node="item.body" /></div>
				</article>
			</template>
			<template v-else>
				<span :class="styles.marker" :data-tone="isTone(item.tone) ? item.tone : 'neutral'" aria-hidden="true">
					<Icon :name="item.icon ? iconFor(item.icon) : 'history'" :size="14" />
				</span>
				<div :class="styles.event">
					<PersonDisplay v-if="item.actor" :node="{ t: 'person', ...item.actor }" />
					<span>{{ item.text }}</span>
					<time :class="styles.time" :datetime="new Date(item.time).toISOString()" :title="absoluteTime(item.time)">
						· {{ relativeTime(item.time) }}
					</time>
				</div>
				<div v-if="item.body" :class="styles.eventBody"><UiNodeView :node="item.body" /></div>
			</template>
		</li>
	</ol>
</template>
