<script setup lang="ts">
/**
 * A page's title, a one-line description and its actions. `leading` holds an avatar or mark
 * beside the title; `eyebrow` a small line above it.
 */
import { css } from "styled-system/css";

const props = defineProps<{ title: string; description?: string }>();

const styles = {
	root: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: { base: "flex-start", md: "center" },
		justifyContent: "space-between",
		columnGap: "6",
		rowGap: "4",
		mb: { base: "5", md: "6" },
	}),
	lead: css({ display: "flex", alignItems: "center", gap: "3.5", minW: 0, flex: "1 1 20rem" }),
	text: css({ minW: 0 }),
	title: css({
		fontSize: { base: "xl", md: "2xl" },
		fontWeight: "semibold",
		letterSpacing: "-0.02em",
		lineHeight: "1.25",
		color: "fg.default",
		overflowWrap: "anywhere",
	}),
	description: css({ color: "fg.muted", mt: "1", maxW: "2xl", fontSize: "md", textWrap: "pretty" }),
	actions: css({ display: "flex", gap: "2", alignItems: "center", flexWrap: "wrap" }),
};
</script>

<template>
	<header :class="styles.root">
		<div :class="styles.lead">
			<slot name="leading" />
			<div :class="styles.text">
				<slot name="eyebrow" />
				<h1 :class="styles.title">{{ props.title }}</h1>
				<p v-if="props.description || $slots.description" :class="styles.description">
					<slot name="description">{{ props.description }}</slot>
				</p>
			</div>
		</div>
		<div v-if="$slots.actions" :class="styles.actions"><slot name="actions" /></div>
	</header>
</template>
