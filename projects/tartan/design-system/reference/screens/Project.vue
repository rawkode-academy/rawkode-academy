<script setup lang="ts">
import { ref } from "vue";
import { RouterLink } from "vue-router";
import { FileList, Item, Page, PageTitle, PlaceBar, Prose, Section } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import CodeBar from "../CodeBar.vue";
import { changes, files, openspec, places } from "../data/index.ts";
import Tools from "../Tools.vue";

const list = files.tartan.map((f) => ({ ...f, to: "/project", changeTo: "/pull" }));
const side = ref<"main" | "work">("main");
const readme = css({ mt: "10", pt: "7", borderTopWidth: "1px", borderColor: "border.default" });
</script>

<template>
	<Page v-model:side="side" title="Tartan">
		<template #place><PlaceBar :steps="places.project" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Tartan">An event-driven Git forge, in <code>projects/tartan</code></PageTitle>
		<CodeBar note="cuenv project, Applications" url="https://code.rawkode.dev/rawkode-academy/monorepo.git" />
		<FileList :files="list" />
		<div :class="readme">
			<Prose size="lg">
				<h2>Tartan</h2>
				<p>An event-driven Git forge. The backend is Rust on <a href="https://rivet.dev">Rivet Actors</a>; Git hosting and repository storage are <b>walgit</b>, which keeps repositories in an S3-compatible object store (RustFS in development). The web interface is Astro with Vue single-file components and Panda CSS.</p>
			</Prose>
		</div>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="Pull requests here" count="2 of 4">
				<template #action><RouterLink to="/pull">New</RouterLink></template>
				<Item status="running" title="Retry landings, name calling extensions, reserve refs" meta="83, tartan / test is running" to="/pull" />
				<Item status="draft" title="Remove what was left of Fly.io" meta="81, draft, 6 hours ago" to="/pull" />
			</Section>
			<Section title="Issues here" count="1 of 2">
				<template #action><RouterLink to="/issue">New</RouterLink></template>
				<Item status="issue" title="Keep daily metric summaries for five years" meta="4, one of its seven parts is here" to="/issue" />
			</Section>
			<Section title="Pipelines" count="4">
				<template #action><RouterLink to="/build">Run one</RouterLink></template>
				<Item status="passed" status-label="Passed" title="test" meta="Rust, extensions, web and docs. main needs it." to="/build" />
				<Item status="passed" status-label="Passed" title="image" meta="The forge’s container, on main only" to="/build" />
				<Item status="passed" status-label="Passed" title="integration" meta="The workspace’s tests" to="/build" />
				<Item status="passed" status-label="Passed" title="e2e" meta="The end-to-end suites" to="/build" />
			</Section>
			<Section title="Specifications" :count="openspec.specs.length" from="OpenSpec">
				<template #action><RouterLink to="/extension">Read them</RouterLink></template>
			</Section>
			<Section title="Landed lately">
				<template #action><RouterLink to="/project">All changes</RouterLink></template>
				<Item v-for="c in changes" :key="c.sha" status="landed" :title="c.title" :meta="`${c.sha}, ${c.files} ${c.files === 1 ? 'file' : 'files'}`" to="/pull" />
			</Section>
		</template>
	</Page>
</template>
