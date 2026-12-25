<script setup lang="ts">
import WorkSide from "../components/WorkSide.vue";
/**
 * An extension's page, mounted generically: `/:org/:repo/-/x/:ext/<page route>`, or under the
 * extension's tab alias (`/:org/:repo/issues/7`). The page is the extension's page contribution
 * whose route matches what follows its base; its parameters go to the render. A page that shows
 * an entity (see `pageEntity`) gets that entity's panels beside it, from every extension, or at
 * the end of its document's aside when the document is a `split`. It also gets the entity's views,
 * chosen by a switch above it: the page opens on the first one that is for this entity.
 */
import { computed, defineComponent, h, inject, nextTick, onBeforeUnmount, provide, ref, shallowRef, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { tabs as tabsRecipe } from "styled-system/recipes";
import ExtSlot from "../components/ext/ExtSlot.vue";
import ExtView from "../components/ext/ExtView.vue";
import MoveIssueButton from "../components/issues/MoveIssueButton.vue";
import { Icon, Skeleton } from "../components/ds/index.ts";
import MissingNotice from "../components/ui/MissingNotice.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { registry } from "../lib/client.ts";
import { entityPanels, entityViews, matchPage, pageEntity, resolveAlias } from "../lib/contributions.ts";
import { changeShown, viewKey, viewsFor } from "../lib/entity-views.ts";
import { iconFor } from "../lib/icons.ts";
import { workOutlet } from "../lib/layout.ts";
import { pagePanelsKey } from "../lib/page-panels.ts";
import { pullChanged } from "../lib/pulls.ts";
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
			hasPanels.value && entity.value && !active.value
				? h(ExtSlot, { org: org.value, repo: repo.value, slot: `entity.panel:${entity.value.kind}`, view: panelView.value })
				: null,
	}),
);

// The entity's views. Those that name paths are for an entity that changes one, which the
// document's own diff tells: until it has, a page that may open on a view shows neither.
const views = computed(() => (entity.value ? entityViews(all.value, entity.value.kind) : []));
const page = shallowRef<UiDocument>();
const shownChange = computed(() => (views.value.some((v) => v.paths?.length) ? changeShown(page.value) : null));
const paths = shallowRef<string[] | null>(null);
/** Whether it is settled which view the page opens on. */
const settled = ref(false);
/** How long a page may wait for that before it shows its own content. */
const SETTLE_MS = 2500;
let settling: ReturnType<typeof setTimeout> | undefined;
/** The page was already showing its own content when a view turned out to match: it stays there. */
const stayed = ref(false);
const settle = () => {
	clearTimeout(settling);
	settled.value = true;
};
const entityKey = computed(() => (entity.value ? [org.value, repo.value, entity.value.kind, entity.value.id].join("\u0000") : ""));
watch(entityKey, () => {
	page.value = undefined;
	paths.value = null;
	settled.value = stayed.value = false;
	clearTimeout(settling);
	settling = setTimeout(() => {
		stayed.value = !settled.value;
		settle();
	}, SETTLE_MS);
}, { immediate: true });
onBeforeUnmount(() => clearTimeout(settling));
watch(
	[page, () => shownChange.value?.base_sha, () => shownChange.value?.head_sha],
	async () => {
		if (!page.value) return;
		const key = entityKey.value;
		const range = shownChange.value;
		// A failed read leaves the page's own content, which says what is wrong.
		const found = range ? await pullChanged(org.value, repo.value, range).then((c) => c.paths, () => null) : null;
		if (key !== entityKey.value || range !== shownChange.value) return;
		paths.value = found ?? paths.value;
		settle();
	},
);
const offered = computed(() => viewsFor(views.value, paths.value));
const active = computed(() => {
	const wanted = route.query.view;
	if (wanted === OWN) return null;
	const found = offered.value.find((v) => viewKey(offered.value, v) === wanted);
	return found ?? (stayed.value ? null : offered.value[0] ?? null);
});
/** The name of the page's own content in the address. */
const OWN = "page";
// An alternative view keeps the original document mounted but hidden.
// Return its controls to the hidden document while the alternative is on screen.
const outlet = inject(workOutlet, null);
const deciding = computed(() => views.value.length > 0 && !settled.value && !active.value && route.query.view !== OWN);
const viewLink = (view: string) => ({ path: route.path, query: { ...route.query, view } });

const onDoc = (doc: UiDocument | undefined) => {
	if (doc) page.value = doc;
	split.value = doc?.root.t === "split";
	// A link to a section (`#new-issue`) scrolls once the document is there.
	if (doc && route.hash) void nextTick(() => document.getElementById(route.hash.slice(1))?.scrollIntoView());
};

provide(workOutlet, computed(() => active.value || deciding.value ? null : outlet?.value ?? null));

const styles = {
	aside: css({ display: "grid", gap: "4", position: { lg: "sticky" }, top: { lg: "20" } }),
	switch: css({ mb: "5" }),
	tools: css({ display: "flex", justifyContent: "flex-end", mb: "3", _empty: { display: "none" } }),
};
const tabStyles = tabsRecipe();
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
		<nav v-if="offered.length" :class="[tabStyles.list, styles.switch]" aria-label="Views">
			<RouterLink
				v-for="v in offered"
				:key="`${v.extension}/${v.id}`"
				:to="viewLink(viewKey(offered, v))"
				:class="tabStyles.tab"
				:aria-current="v === active ? 'page' : 'false'"
			>
				<Icon :name="iconFor(v.icon)" :size="14" /> {{ v.title ?? v.extensionName }}
			</RouterLink>
			<RouterLink :to="viewLink(OWN)" :class="tabStyles.tab" :aria-current="active ? 'false' : 'page'">
				{{ match.contribution.title ?? match.contribution.extensionName }}
			</RouterLink>
		</nav>
		<Skeleton v-if="deciding" :rows="6" />
		<div v-show="!deciding">
			<div>
				<div v-show="!active">
					<ExtView :org="org" :repo="repo" :contribution="match.contribution" :view="view" page @doc="onDoc" @failed="settle" />
				</div>
				<KeepAlive :max="4">
					<ExtView
						v-if="active"
						:key="`${entityKey}/${active.extension}/${active.id}`"
						:org="org"
						:repo="repo"
						:contribution="active"
						:view="panelView"
					/>
				</KeepAlive>
			</div>
			<WorkSide v-if="!deciding && hasPanels && (active || !split)" title="Panels">
				<div :class="styles.aside" aria-label="Panels">
					<ExtSlot :org="org" :repo="repo" :slot="`entity.panel:${entity!.kind}`" :view="panelView" />
				</div>
			</WorkSide>
		</div>
	</template>
</template>
