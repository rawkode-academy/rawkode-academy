<script setup lang="ts">
/**
 * The document owns its main content and the controls on the work side.
 * A page that shows an
 * entity puts that entity's panels (from every extension) at the end of the aside.
 */
import WorkSide from "../WorkSide.vue";
import { inject } from "vue";
import { css } from "styled-system/css";
import { pagePanelsKey } from "../../lib/page-panels.ts";
import type { NodeOf } from "../../lib/tartan-ui.ts";
import { UiNodeView } from "./nodes.ts";

const props = defineProps<{ node: NodeOf<"split"> }>();
const panels = inject(pagePanelsKey, null);

const styles = {
	root: css({ display: "grid", gap: "5", minW: 0 }),
	main: css({ display: "grid", gap: "5", gridTemplateColumns: "minmax(0, 1fr)", alignContent: "start" }),
	aside: css({
		display: "grid",
		gap: "5",
		gridTemplateColumns: "minmax(0, 1fr)",
		alignContent: "start",
		position: { lg: "sticky" },
		top: { lg: "4" },
	}),
};
</script>

<template>
	<div :class="styles.root" data-split>
		<div :class="styles.main">
			<UiNodeView v-for="(child, index) in props.node.main" :key="index" :node="child" />
		</div>
		<WorkSide v-if="props.node.aside?.length || panels">
			<div :class="styles.aside" aria-label="Details" role="region">
				<UiNodeView v-for="(child, index) in props.node.aside ?? []" :key="index" :node="child" />
				<component :is="panels" v-if="panels" />
			</div>
		</WorkSide>
	</div>
</template>
