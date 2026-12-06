<script setup lang="ts">
/** A `timeline`: entries with their time, who, text and an optional node, newest as given. */
import { css } from "styled-system/css";
import { isTone, type NodeOf } from "../../lib/tartan-ui.ts";
import { absoluteTime, relativeTime } from "../../lib/time.ts";
import PersonDisplay from "../PersonDisplay.vue";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"timeline"> }>();

const styles = {
	list: css({ display: "grid", gap: "0", pl: "1" }),
	item: css({
		position: "relative",
		display: "grid",
		gap: "1",
		pl: "6",
		pb: "4",
		borderLeftWidth: "2px",
		borderColor: "border.default",
		"&:last-child": { borderColor: "transparent", pb: "0" },
	}),
	dot: css({
		position: "absolute",
		left: "-7px",
		top: "1",
		w: "3",
		h: "3",
		borderRadius: "full",
		borderWidth: "2px",
		borderColor: "bg.canvas",
		bg: "fg.subtle",
		"&[data-tone=success]": { bg: "success.solid" },
		"&[data-tone=danger]": { bg: "danger.solid" },
		"&[data-tone=warning]": { bg: "warning.solid" },
		"&[data-tone=info]": { bg: "info.solid" },
	}),
	head: css({ display: "flex", flexWrap: "wrap", alignItems: "baseline", gap: "1.5", fontSize: "md" }),
	time: css({ fontSize: "sm", color: "fg.subtle" }),
};
</script>

<template>
	<ol :class="styles.list">
		<li v-for="(item, index) in props.node.items" :key="index" :class="styles.item">
			<span :class="styles.dot" :data-tone="isTone(item.tone) ? item.tone : 'neutral'" aria-hidden="true" />
			<div :class="styles.head">
				<PersonDisplay v-if="item.actor" :node="{ t: 'person', ...item.actor }" />
				<span>{{ item.text }}</span>
				<time :class="styles.time" :datetime="new Date(item.time).toISOString()" :title="absoluteTime(item.time)">
					{{ relativeTime(item.time) }}
				</time>
			</div>
			<UiNodeView v-if="item.body" :node="item.body" />
		</li>
	</ol>
</template>
