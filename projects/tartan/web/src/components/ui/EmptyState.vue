<script setup lang="ts">
import { css } from "styled-system/css";
import Icon, { type IconName } from "./Icon.vue";

const props = defineProps<{ icon: IconName; title?: string; description?: string }>();

const styles = {
	root: css({
		display: "flex",
		flexDirection: "column",
		alignItems: "center",
		textAlign: "center",
		gap: "1.5",
		py: { base: "10", md: "14" },
		px: "6",
		borderWidth: "1px",
		borderStyle: "dashed",
		borderColor: "border.strong",
		borderRadius: "xl",
		bg: "bg.surface",
	}),
	icon: css({
		display: "grid",
		placeItems: "center",
		w: "12",
		h: "12",
		borderRadius: "xl",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		color: "fg.muted",
		boxShadow: "xs",
		mb: "3",
	}),
	title: css({ fontSize: "lg", fontWeight: "semibold", color: "fg.default", letterSpacing: "-0.01em" }),
	description: css({ color: "fg.muted", maxW: "md", fontSize: "md", textWrap: "pretty", "& code": { fontSize: "sm" } }),
	actions: css({ display: "flex", gap: "2", mt: "4", flexWrap: "wrap", justifyContent: "center" }),
};
</script>

<template>
	<div :class="styles.root">
		<span :class="styles.icon"><Icon :name="props.icon" :size="20" /></span>
		<div :class="styles.title"><slot name="title">{{ props.title }}</slot></div>
		<p v-if="$slots.description || props.description" :class="styles.description">
			<slot name="description">{{ props.description }}</slot>
		</p>
		<div v-if="$slots.default" :class="styles.actions"><slot /></div>
	</div>
</template>
