<script setup lang="ts">
/**
 * An extension's page, mounted generically: `/:org/:repo/-/x/:ext/<page route>`, or under the
 * extension's tab alias (`/:org/:repo/issues/7`). The page is the extension's page contribution
 * whose route matches what follows its base; its parameters go to the render. A page that shows
 * an entity (see `pageEntity`) gets that entity's panels beside it, from every extension, or at
 * the end of its document's aside when the document is a `split`.
 */
import { computed, defineComponent, h, nextTick, provide, ref } from "vue";
import { useRoute } from "vue-router";
import { css } from "styled-system/css";
import ExtSlot from "../components/ext/ExtSlot.vue";
import ExtView from "../components/ext/ExtView.vue";
import MoveIssueButton from "../components/issues/MoveIssueButton.vue";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { registry } from "../lib/client.ts";
import { entityPanels, matchPage, pageEntity, resolveAlias } from "../lib/contributions.ts";
import { pagePanelsKey } from "../lib/page-panels.ts";
import { useRepo } from "../lib/repo-context.ts";
import type { UiDocument } from "../lib/tartan-ui.ts";
import { joinPath, repoLocation } from "../lib/paths.ts";

const { org, scope: repo } = useRepo();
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
/** Issues' issue page offers to move the issue to another installation (the forge's move, not Issues'). */
const movable = computed(() => {
	if (extension.value !== "issues.tartan.rawkode.academy" || match.value?.contribution.page?.id !== "issue") return null;
	const number = Number(match.value.params.number);
	return Number.isInteger(number) && number > 0 ? number : null;
});
const panelView = computed(() => (entity.value ? { entity: entity.value } : undefined));
const hasPanels = computed(() => !!entity.value && entityPanels(all.value, entity.value.kind).length > 0);

// A document laid out as a `split` shows the entity's panels in its own aside.
const split = ref(false);
provide(
	pagePanelsKey,
	defineComponent({
		name: "PagePanels",
		setup: () => () =>
			hasPanels.value && entity.value
				? h(ExtSlot, { org: org.value, repo: repo.value, slot: `entity.panel:${entity.value.kind}`, view: panelView.value })
				: null,
	}),
);

const onDoc = (doc: UiDocument | undefined) => {
	split.value = doc?.root.t === "split";
	// A link to a section (`#new-issue`) scrolls once the document is there.
	if (doc && route.hash) void nextTick(() => document.getElementById(route.hash.slice(1))?.scrollIntoView());
};

const styles = {
	grid: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "minmax(0, 1fr) 320px", "2xl": "minmax(0, 1fr) 360px" },
		gap: "6",
		alignItems: "start",
	}),
	aside: css({ display: "grid", gap: "4", position: { lg: "sticky" }, top: { lg: "20" } }),
	tools: css({ display: "flex", justifyContent: "flex-end", mb: "3", _empty: { display: "none" } }),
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
	<template v-else>
		<div v-if="movable" :class="styles.tools"><MoveIssueButton :number="movable" /></div>
		<div v-if="hasPanels && !split" :class="styles.grid">
			<ExtView :org="org" :repo="repo" :contribution="match.contribution" :view="view" page @doc="onDoc" />
			<aside :class="styles.aside" aria-label="Panels">
				<ExtSlot :org="org" :repo="repo" :slot="`entity.panel:${entity!.kind}`" :view="panelView" />
			</aside>
		</div>
		<ExtView v-else :org="org" :repo="repo" :contribution="match.contribution" :view="view" page @doc="onDoc" />
	</template>
</template>
