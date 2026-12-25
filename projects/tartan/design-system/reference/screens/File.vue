<script setup lang="ts">
import { ref } from "vue";
import { RouterLink } from "vue-router";
import { Button, CodeLines, CopyButton, Item, Page, PageTitle, PlaceBar, Section } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { blame, places } from "../data/index.ts";
import Tools from "../Tools.vue";

const picked = ref<string | undefined>("15f4106");
const side = ref<"main" | "work">("main");
const pick = (id?: string) => (picked.value = picked.value === id ? undefined : id);
const styles = {
	code: css({ mt: "4", mx: "calc(var(--page-gutter) * -1)", py: "2", borderTopWidth: "1px", borderColor: "border.default" }),
	muted: css({ color: "fg.muted", mb: "2" }),
};
</script>

<template>
	<Page v-model:side="side" title="tartan.cue" work-label="History">
		<template #place><PlaceBar :steps="places.file" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="tartan.cue" summary="156 lines on main">
			<template #actions><Button>Raw</Button><CopyButton :value="blame.lines.map((l) => l.text).join('\n')" /><Button>Edit</Button></template>
		</PageTitle>
		<div :class="styles.code"><CodeLines :lines="blame.lines" :selected="picked" label="tartan.cue" wrap @line="(line) => pick(line.change)" /></div>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="Who wrote these lines">
				<template #action><RouterLink to="/file">Whole history</RouterLink></template>
				<p :class="styles.muted">Pick a change to see its lines.</p>
				<Item v-for="c in blame.changes" :key="c.id" pick :picked="picked === c.id" status="landed" :title="c.title" :meta="`${c.id}, ${c.date}, ${c.lines} ${c.lines === 1 ? 'line' : 'lines'} here`" @pick="pick(c.id)" />
			</Section>
			<Section title="What it does"><p>How Tartan hosts this repository: its icon, its extensions, who may do what and what must pass before anything lands.</p></Section>
		</template>
	</Page>
</template>
