<script setup lang="ts">
/**
 * An extension's own page. The left is the extension's to draw, with the same pieces as the
 * rest; the right is Tartan's, and holds what the extension says is happening.
 */
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { Button, EmptyState, Fact, Facts, Input, Item, Page, PageTitle, PlaceBar, Section } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { openspec, places } from "../data/index.ts";
import Tools from "../Tools.vue";

const side = ref<"main" | "work">("main");
const filter = ref("");
const shown = computed(() => openspec.specs.filter((s) => `${s.name} ${s.purpose}`.toLowerCase().includes(filter.value.trim().toLowerCase())));
const requirements = openspec.specs.reduce((n, s) => n + s.requirements, 0);
const flying = computed(() => [...openspec.changes].sort((a, b) => a.tasks - a.done - (b.tasks - b.done) || a.name.localeCompare(b.name)));
const ready = computed(() => flying.value.filter((c) => c.done === c.tasks));
const left = computed(() => flying.value.filter((c) => c.done < c.tasks));
const styles = {
	filter: css({ w: "44" }),
	list: css({ listStyle: "none", mt: "4" }),
	row: css({ display: "grid", gridTemplateColumns: { base: "minmax(0, 1fr) auto", md: "12rem minmax(0, 1fr) auto" }, columnGap: "6", py: "2" }),
	name: css({ fontWeight: "semibold", borderRadius: "xs", focusRing: "outside", _hover: { textDecoration: "underline", textUnderlineOffset: "3px" } }),
	purpose: css({ color: "fg.muted", gridColumn: { base: "1 / -1", md: "auto" }, gridRow: { base: "2", md: "auto" } }),
	count: css({ color: "fg.muted", whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums" }),
};
</script>

<template>
	<Page v-model:side="side" title="Specifications" main-label="Specifications" work-label="Changes">
		<template #place><PlaceBar :steps="places.extension" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Specifications" :summary="`${openspec.specs.length} of them, ${requirements} requirements, in projects/tartan/openspec`">
			<template #actions><div :class="styles.filter"><Input v-model="filter" type="search" label="Find a specification" placeholder="Find one" /></div></template>
		</PageTitle>
		<ul :class="styles.list">
			<li v-for="s in shown" :key="s.name" :class="styles.row">
				<div><RouterLink to="/extension" :class="styles.name">{{ s.name }}</RouterLink></div>
				<span :class="styles.purpose">{{ s.purpose }}</span>
				<span :class="styles.count" :title="`${s.requirements} requirements, ${s.scenarios} scenarios`">{{ s.requirements }}</span>
			</li>
		</ul>
		<EmptyState v-if="!shown.length" title="None by that name"><Button @click="filter = ''">Show them all</Button></EmptyState>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="Every task done" :count="ready.length">
				<Item v-for="c in ready" :key="c.name" status="passed" status-label="Done" :title="c.name" :meta="`${c.tasks} tasks`" to="/extension"><template #end><Button>Archive</Button></template></Item>
			</Section>
			<Section title="In flight" :count="left.length">
				<Item v-for="c in left" :key="c.name" status="open" :title="c.name" :meta="`${c.done} of ${c.tasks} tasks done`" to="/extension" />
			</Section>
			<Section title="About this extension">
				<Facts>
					<Fact name="From" value="OpenSpec 0.2.0" />
					<Fact name="Set in"><RouterLink to="/file"><code>projects/tartan/tartan.cue</code></RouterLink></Fact>
					<Fact name="Archived" :value="`${openspec.archived} changes`" />
				</Facts>
			</Section>
		</template>
	</Page>
</template>
