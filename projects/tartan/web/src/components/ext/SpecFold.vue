<script setup lang="ts">
/** A part of a specification behind its title. Parts with the same `group` open one at a time. */
import { css } from "styled-system/css";
import { Icon } from "../ds/index.ts";

const props = defineProps<{ title: string; note?: string; open?: boolean; group?: string }>();

const styles = {
	fold: css({ borderTopWidth: "1px", borderColor: "border.default", "&[open] > summary > svg": { transform: "rotate(90deg)" } }),
	summary: css({
		display: "flex",
		alignItems: "baseline",
		gap: "2",
		py: "2.5",
		cursor: "pointer",
		listStyle: "none",
		borderRadius: "sm",
		focusRing: "outside",
		_hover: { color: "accent.fg" },
		"&::-webkit-details-marker": { display: "none" },
		"& > svg": { flexShrink: 0, alignSelf: "center", color: "fg.subtle" },
	}),
	title: css({ fontWeight: "semibold", minW: 0, flex: "1", overflowWrap: "anywhere" }),
	note: css({ flexShrink: 0, fontSize: "sm", color: "fg.muted" }),
	body: css({ pb: "5", ps: { md: "6" }, display: "grid", gap: "4", gridTemplateColumns: "minmax(0, 1fr)" }),
};
</script>

<template>
	<details :class="styles.fold" :open="props.open" :name="props.group">
		<summary :class="styles.summary">
			<Icon name="chevron-right" :size="14" />
			<slot name="lead" />
			<span :class="styles.title">{{ props.title }}</span>
			<span v-if="props.note" :class="styles.note">{{ props.note }}</span>
		</summary>
		<div :class="styles.body"><slot /></div>
	</details>
</template>
