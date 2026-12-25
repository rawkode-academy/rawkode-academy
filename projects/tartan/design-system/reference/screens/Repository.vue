<script setup lang="ts">
import { computed, ref } from "vue";
import { RouterLink } from "vue-router";
import { Button, FileList, Item, Page, PageTitle, PlaceBar, Prose, RepoIcon, Section, Weave } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import CodeBar from "../CodeBar.vue";
import { activity, files, icon, openspec, places, today } from "../data/index.ts";
import Tools from "../Tools.vue";

const total = Object.entries(activity).reduce((sum, [day, n]) => (day >= "2026-06-29" ? sum + n : sum), 0);
const list = computed(() => files.root.map((f) => ({ ...f, to: f.name === "projects" ? "/project" : f.name === "tartan.cue" ? "/file" : "/repository", changeTo: "/pull" })));
const side = ref<"main" | "work">("main");
const ready = openspec.changes.filter((c) => c.done === c.tasks).length;
const styles = { readme: css({ mt: "10", pt: "7", borderTopWidth: "1px", borderColor: "border.default" }), muted: css({ color: "fg.muted" }) };
</script>

<template>
	<Page v-model:side="side" title="monorepo" work-label="Work, 2 waiting">
		<template #place><PlaceBar :steps="places.repository" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="monorepo" summary="76 projects, MIT licence"><template #icon><RepoIcon name="monorepo" :src="icon('rawkode-academy/monorepo')" size="lg" /></template></PageTitle>
		<CodeBar note="79 branches" url="https://code.rawkode.dev/rawkode-academy/monorepo.git" />
		<FileList :files="list" />
		<div :class="styles.readme">
			<Prose size="lg">
				<h2>Rawkode Academy</h2>
				<p>Welcome to the Rawkode Academy GitHub organization! We’re dedicated to providing high-quality educational content for developers, focusing on cloud-native technologies, DevOps practices, and modern software development.</p>
				<h3>What We Do</h3>
				<ul>
					<li><b>Live Coding Sessions</b>: real-world problem solving and exploration</li>
					<li><b>Courses</b>: structured learning paths for various technologies</li>
					<li><b>Open Source Projects</b>: learn by contributing to real projects</li>
				</ul>
			</Prose>
		</div>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="Waiting for you" count="2">
				<Item status="waiting" title="Let bsky.app reach the PDS again" meta="Approve its first build" to="/pull"><template #end><Button to="/build">Look</Button></template></Item>
				<Item status="waiting" title="Verify Turnstile before emailing a partnership enquiry" meta="Approve its first build" to="/pull"><template #end><Button to="/build">Look</Button></template></Item>
			</Section>
			<Section title="Pull requests" count="4 open">
				<template #action><RouterLink to="/pull">New</RouterLink></template>
				<Item status="running" title="Retry landings, name calling extensions, reserve refs" meta="83, tartan / test is running" to="/pull" />
				<Item status="draft" title="Remove what was left of Fly.io" meta="81, draft, 6 hours ago" to="/pull" />
			</Section>
			<Section title="Issues" count="2 open">
				<template #action><RouterLink to="/issue">New</RouterLink></template>
				<Item status="issue" title="Keep daily metric summaries for five years" meta="4, feature, nobody is on it" to="/issue" />
				<Item status="issue" title="Run Warpgate on the cluster at rawkode.cloud" meta="3, feature, nobody is on it" to="/issue" />
			</Section>
			<Section title="Builds">
				<template #action><RouterLink to="/build">All builds</RouterLink></template>
				<Item status="passed" title="main passes tartan / test" meta="e39a54a, just now" to="/build" />
			</Section>
			<Section title="Activity" :count="`${total.toLocaleString('en-GB')} changes in 26 weeks`">
				<template #action><RouterLink to="/repository">All changes</RouterLink></template>
				<Weave :days="activity" :end="today" />
			</Section>
			<Section title="Specifications" :count="openspec.specs.length" from="OpenSpec">
				<template #action><RouterLink to="/extension">Read them</RouterLink></template>
				<Item status="open" :title="`${openspec.changes.length} changes in flight`" :meta="`${ready} have every task done`" to="/extension" />
			</Section>
			<Section title="Releases">
				<template #action><RouterLink to="/repository">Draft one</RouterLink></template>
				<p :class="styles.muted">None yet. Push a version tag, such as 1.2.0, to make the first.</p>
			</Section>
		</template>
	</Page>
</template>
