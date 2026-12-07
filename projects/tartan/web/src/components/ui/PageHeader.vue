<script setup lang="ts">
import { css } from "styled-system/css";

const props = defineProps<{ title: string; description?: string }>();

const styles = {
	root: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "flex-end",
		justifyContent: "space-between",
		gap: "4",
		mb: "8",
	}),
	title: css({ fontSize: "3xl", fontWeight: "semibold", letterSpacing: "-0.025em", lineHeight: "1.15" }),
	description: css({ color: "fg.muted", mt: "2", maxW: "2xl", fontSize: "lg", textWrap: "pretty" }),
	actions: css({ display: "flex", gap: "2", alignItems: "center", flexWrap: "wrap" }),
};
</script>

<template>
	<header :class="styles.root">
		<div>
			<slot name="eyebrow" />
			<h1 :class="styles.title">{{ props.title }}</h1>
			<p v-if="props.description" :class="styles.description">{{ props.description }}</p>
		</div>
		<div v-if="$slots.actions" :class="styles.actions"><slot name="actions" /></div>
	</header>
</template>
