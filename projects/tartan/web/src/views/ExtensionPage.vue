<script setup lang="ts">
/**
 * An extension's page, mounted generically: `/:org/:repo/-/x/:ext/<page route>`, or under the
 * extension's tab alias (`/:org/:repo/issues/7`). The page is the extension's page contribution
 * whose route matches what follows its base; its parameters go to the render. A page that shows
 * an entity (see `pageEntity`) gets that entity's panels beside it, from every extension.
 */
import { computed, nextTick, onBeforeUnmount, watch } from "vue";
import { useRoute } from "vue-router";
import { css } from "styled-system/css";
import ExtSlot from "../components/ext/ExtSlot.vue";
import ExtView from "../components/ext/ExtView.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { registry } from "../lib/client.ts";
import { entityPanels, matchPage, pageEntity, resolveAlias } from "../lib/contributions.ts";
import { layout } from "../lib/layout.ts";
import { useRepo } from "../lib/repo-context.ts";
import type { UiDocument, UiNode } from "../lib/tartan-ui.ts";
import { joinPath, repoLocation } from "../lib/paths.ts";

const { org, repo } = useRepo();
const route = useRoute();

const all = computed(() => registry.get(org.value, repo.value));
const extension = computed(() => {
	if (typeof route.params.ext === "string") return route.params.ext;
	return typeof route.params.alias === "string" ? resolveAlias(all.value, route.params.alias) : null;
});
const rest = computed(() => {
	const value = route.params.rest;
	return (Array.isArray(value) ? value : value ? [value] : []).join("/");
});
const match = computed(() => (extension.value ? matchPage(all.value, extension.value, rest.value) : null));
const entity = computed(() => (match.value ? pageEntity(all.value, match.value.contribution, match.value.params) : null));
const view = computed(() => ({ route: rest.value }));
const panelView = computed(() => (entity.value ? { entity: entity.value } : undefined));
const hasPanels = computed(() => !!entity.value && entityPanels(all.value, entity.value.kind).length > 0);

// A board needs the width of the window.
const hasBoard = (node: UiNode): boolean =>
	node.t === "board" || ("children" in node && Array.isArray(node.children) && node.children.some(hasBoard));
const onDoc = (doc: UiDocument | undefined) => {
	layout.wide = !!doc && hasBoard(doc.root);
	// A link to a section (`#new-issue`) scrolls once the document is there.
	if (doc && route.hash) void nextTick(() => document.getElementById(route.hash.slice(1))?.scrollIntoView());
};
watch(match, (found) => {
	if (!found) layout.wide = false;
});
onBeforeUnmount(() => (layout.wide = false));

const styles = {
	grid: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "minmax(0, 1fr) 320px" },
		gap: "6",
		alignItems: "start",
	}),
	aside: css({ display: "grid", gap: "4", position: { lg: "sticky" }, top: { lg: "20" } }),
};
</script>

<template>
	<ProblemAlert
		v-if="!all && registry.error(org, repo)"
		:error="registry.error(org, repo)"
		@retry="registry.refresh(org, repo)"
	/>
	<Skeleton v-else-if="!all" :rows="4" />
	<MissingNotice
		v-else-if="!match"
		:what="`${joinPath(org, repo)}/-/${route.params.alias ?? `x/${route.params.ext}`}${rest ? `/${rest}` : ''}`"
		:back="repoLocation(org, repo)"
		:back-label="`Back to ${repo}`"
	/>
	<div v-else-if="hasPanels" :class="styles.grid">
		<ExtView :org="org" :repo="repo" :contribution="match.contribution" :view="view" page @doc="onDoc" />
		<aside :class="styles.aside" aria-label="Panels">
			<ExtSlot :org="org" :repo="repo" :slot="`entity.panel:${entity!.kind}`" :view="panelView" />
		</aside>
	</div>
	<ExtView v-else :org="org" :repo="repo" :contribution="match.contribution" :view="view" page @doc="onDoc" />
</template>
