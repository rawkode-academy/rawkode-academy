<script setup lang="ts">
/**
 * A `split`: the page's content beside a narrower aside, which sits under it on narrow
 * screens and stays in view while the content scrolls on wide ones. A page that shows an
 * entity puts that entity's panels (from every extension) at the end of the aside.
 */
import { inject } from "vue";
import { css } from "styled-system/css";
import { pagePanelsKey } from "../../lib/page-panels.ts";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"split"> }>();
const panels = inject(pagePanelsKey, null);

const styles = {
	root: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "minmax(0, 1fr) 20rem", "2xl": "minmax(0, 1fr) 22rem" },
		gap: { base: "6", lg: "8", xl: "10" },
		alignItems: "start",
	}),
	main: css({ display: "grid", gap: "5", gridTemplateColumns: "minmax(0, 1fr)", alignContent: "start" }),
	aside: css({
		display: "grid",
		gap: "5",
		gridTemplateColumns: "minmax(0, 1fr)",
		alignContent: "start",
		position: { lg: "sticky" },
		top: { lg: "4" },
		pl: { lg: "6" },
		borderLeftWidth: { lg: "1px" },
		borderColor: "border.default",
	}),
};
</script>

<template>
	<div :class="styles.root" data-split>
		<div :class="styles.main">
			<UiNodeView v-for="(child, index) in props.node.main" :key="index" :node="child" />
		</div>
		<aside v-if="props.node.aside?.length || panels" :class="styles.aside" aria-label="Details">
			<UiNodeView v-for="(child, index) in props.node.aside ?? []" :key="index" :node="child" />
			<component :is="panels" v-if="panels" />
		</aside>
	</div>
</template>
