<script setup lang="ts">
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { Button, EmptyState, Input, Item, Page, PageTitle, PlaceBar, RepoIcon, Section } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { icon, places } from "../data/index.ts";
import Tools from "../Tools.vue";

const repositories = [
	{ path: "rawkode-academy/monorepo", name: "monorepo", group: "rawkode-academy", change: "Give the repository its Tartan icon", when: "just now" },
	{ path: "rawkode", name: "rawkode", change: "Sign commits on Tartan with tt", when: "today" },
	{ path: "cuenv/monorepo", name: "monorepo", group: "cuenv", change: "Choose how a task’s output is printed", when: "yesterday" },
	{ path: "kubernetes/apsides", name: "Apsides", group: "kubernetes", change: "Move to cuenv 0.94.0", when: "yesterday" },
	{ path: "applications/rockhopper", name: "Rockhopper", group: "applications", change: "Stop recompiling GPUI’s shaders on every hotkey press", when: "yesterday" },
	{ path: "atproto/alteran", name: "Alteran", group: "atproto", change: "Compare DPoP htu without the query string", when: "2 weeks ago" },
	{ path: "applications/flipper", name: "Flipper", group: "applications", change: "Focus the browser a number opens", when: "2 weeks ago" },
	{ path: "applications/chinstrap", name: "Chinstrap", group: "applications", change: "Open an existing video to add segments to it", when: "3 weeks ago" },
	{ path: "applications/eloquawk", name: "Eloquawk", group: "applications", change: "Add a Nudges section with local, encrypted dismissal", when: "4 weeks ago" },
	{ path: "applications/antarctical", name: "Antarctical", group: "applications", change: "Google Tasks in the calendar views", when: "4 weeks ago" },
	{ path: "kubernetes/kubectl-ditto", name: "kubectl-ditto", group: "kubernetes", change: "Align Cargo license metadata with the MIT license", when: "8 months ago" },
];
const filter = ref("");
const shown = computed(() => repositories.filter((r) => `${r.path} ${r.name}`.toLowerCase().includes(filter.value.trim().toLowerCase())));
const side = ref<"main" | "work">("main");

const styles = {
	list: css({ listStyle: "none", mt: "3" }),
	row: css({ display: "flex", alignItems: "center", gap: "4", py: "2.5", borderRadius: "md", focusRing: "outside", "&:hover b": { textDecoration: "underline", textUnderlineOffset: "3px" } }),
	text: css({ flex: "1", minW: "0" }),
	name: css({ fontSize: "lg", lineHeight: "1.5rem", fontWeight: "semibold" }),
	muted: css({ color: "fg.muted" }),
	change: css({ display: "block", color: "fg.muted", truncate: true }),
	when: css({ color: "fg.muted", whiteSpace: "nowrap" }),
	filter: css({ w: "44" }),
};
</script>

<template>
	<Page v-model:side="side" title="Repositories" main-label="Repositories" work-label="Work, 2 waiting">
		<template #place><PlaceBar :steps="places.home" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Repositories">
			<template #actions>
				<div :class="styles.filter"><Input v-model="filter" type="search" label="Filter repositories" placeholder="Filter" /></div>
				<Button>Import</Button>
				<Button variant="solid">New repository</Button>
			</template>
		</PageTitle>
		<ul :class="styles.list">
			<li v-for="r in shown" :key="r.path">
				<RouterLink to="/repository" :class="styles.row">
					<RepoIcon :name="r.name" :src="icon(r.path)" />
					<span :class="styles.text"><b :class="styles.name">{{ r.name }}</b><span v-if="r.group" :class="styles.muted"> in {{ r.group }}</span><span :class="styles.change">{{ r.change }}</span></span>
					<span :class="styles.when">{{ r.when }}</span>
				</RouterLink>
			</li>
		</ul>
		<EmptyState v-if="!shown.length" title="No repository by that name" description="Look for part of its name, or the group it is in."><Button @click="filter = ''">Show them all</Button></EmptyState>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="Waiting for you" count="2">
				<Item status="waiting" status-label="Waiting" title="Let bsky.app reach the PDS again" meta="monorepo, approve its first build" to="/pull"><template #end><Button to="/build">Look</Button></template></Item>
				<Item status="waiting" status-label="Waiting" title="Verify Turnstile before emailing a partnership enquiry" meta="monorepo, approve its first build" to="/pull"><template #end><Button to="/build">Look</Button></template></Item>
			</Section>
			<Section title="Your pull requests" count="2 open">
				<template #action><RouterLink to="/">All</RouterLink></template>
				<Item status="running" title="Retry landings, name calling extensions, reserve refs" meta="monorepo, tartan / test is running" to="/pull" />
				<Item status="draft" title="Remove what was left of Fly.io" meta="monorepo, draft" to="/pull" />
			</Section>
			<Section title="Nobody is on these" count="2 issues">
				<template #action><RouterLink to="/">All</RouterLink></template>
				<Item status="issue" title="Keep daily metric summaries for five years" meta="monorepo, due 23 March 2027" to="/issue" />
				<Item status="issue" title="Run Warpgate on the cluster at rawkode.cloud" meta="monorepo" to="/issue" />
			</Section>
			<Section title="Released lately">
				<template #action><RouterLink to="/">All</RouterLink></template>
				<Item status="landed" title="cuenv 0.94.0" meta="5 days ago" to="/" />
				<Item status="landed" title="Alteran 0.10.4" meta="2 weeks ago" to="/" />
			</Section>
		</template>
	</Page>
</template>
