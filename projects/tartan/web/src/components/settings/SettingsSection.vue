<script setup lang="ts">
/**
 * One section of Settings: its title and a one-line description on the left, its panels on the
 * right (stacked under the title on a narrow screen). Panels use `panel` from `./panel.ts`.
 */
import { css } from "styled-system/css";

const props = defineProps<{ title: string; description?: string; id: string }>();

const styles = {
	root: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "minmax(0, 16rem) minmax(0, 1fr)" },
		gap: { base: "4", lg: "10" },
		py: { base: "6", lg: "8" },
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		scrollMarginTop: "16",
	}),
	aside: css({ display: "grid", alignContent: "start", gap: "1.5" }),
	title: css({ fontSize: "lg", fontWeight: "semibold", letterSpacing: "-0.01em", color: "fg.default" }),
	description: css({ fontSize: "md", color: "fg.muted", textWrap: "pretty", maxW: "prose" }),
	main: css({ display: "grid", gap: "4", minW: 0, alignContent: "start" }),
};
</script>

<template>
	<section :class="styles.root" :aria-labelledby="props.id">
		<div :class="styles.aside">
			<h2 :id="props.id" :class="styles.title">{{ props.title }}</h2>
			<p v-if="props.description" :class="styles.description">{{ props.description }}</p>
			<slot name="aside" />
		</div>
		<div :class="styles.main"><slot /></div>
	</section>
</template>
