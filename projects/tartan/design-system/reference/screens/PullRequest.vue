<script setup lang="ts">
import { ref } from "vue";
import { RouterLink } from "vue-router";
import { Button, type Check, Comment, CommentBox, DiffLines, LandPanel, notify, Page, PageTitle, PlaceBar, Prose, Section, Timeline, TimelineEvent } from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { textLink } from "@tartan/design-system/recipes";
import { diff, places } from "../data/index.ts";
import Tools from "../Tools.vue";

const side = ref<"main" | "work">("work");
const commenting = ref<string | undefined>("R46");
const method = ref("squash");
const armed = ref(false);
const read = ref(false);
const said = ref<{ text: string }[]>([]);
const draft = ref("");
const checks: Check[] = [
	{
		name: "tartan / test",
		status: "running",
		meta: "Running. main needs it.",
		required: true,
		to: "/build",
		parts: [
			{ name: "Rust", status: "running", to: "/build" },
			{ name: "Extensions", status: "passed", to: "/build" },
			{ name: "Web", status: "passed", to: "/build" },
			{ name: "Docs", status: "passed", to: "/build" },
		],
	},
];
const methods = [
	{ value: "squash", label: "Squash and merge", description: "One commit on main" },
	{ value: "rebase", label: "Rebase and merge", description: "Each commit, replayed on main" },
	{ value: "fast-forward", label: "Fast-forward", description: "The commits as they are" },
];
const arm = (on: boolean) => {
	armed.value = on;
	notify(on ? "It lands when tartan / test passes" : "It won’t land by itself any more", on ? "success" : "neutral", on ? { action: { label: "Undo", run: () => (armed.value = false) } } : {});
};
const say = (text: string) => {
	said.value.push({ text });
	draft.value = "";
	commenting.value = undefined;
};
const current = "src/push_gate.rs";
const styles = {
	head: css({ display: "flex", alignItems: "baseline", flexWrap: "wrap", gap: "2.5", mt: "6", mb: "1.5" }),
	h2: css({ fontWeight: "bold" }),
	muted: css({ color: "fg.muted" }),
	end: css({ ml: "auto" }),
	files: css({ listStyle: "none", columns: { base: "1", sm: "2", lg: "3" }, columnGap: "9", mx: "-2" }),
	file: css({ display: "flex", gap: "2", breakInside: "avoid", px: "2", py: "0.5", fontSize: "sm", borderRadius: "sm", focusRing: "outside", _hover: { "& > :first-child": { textDecoration: "underline", textUnderlineOffset: "3px" } }, "&[aria-current]": { bg: "bg.selected", fontWeight: "semibold" } }),
	name: css({ truncate: true, flexShrink: 1 }),
	area: css({ truncate: true, flex: "1", color: "fg.muted", fontWeight: "normal" }),
	count: css({ color: "fg.muted", fontWeight: "normal", whiteSpace: "nowrap", fontVariantNumeric: "tabular-nums" }),
	diff: css({ mt: "5.5", mx: "calc(var(--page-gutter) * -1)", borderTopWidth: "1px", borderColor: "border.default" }),
	bar: css({ display: "flex", alignItems: "center", flexWrap: "wrap", gap: "3", px: "var(--page-gutter)", py: "3" }),
	path: css({ fontFamily: "mono", fontWeight: "bold" }),
	where: css({ flex: "1", color: "fg.muted" }),
	why: css({ display: "grid", gap: "2.5" }),
	box: css({ mt: "3.5" }),
};
</script>

<template>
	<Page v-model:side="side" title="Retry landings, name calling extensions, reserve refs" main-label="Changes" work-label="Work">
		<template #place><PlaceBar :steps="places.pull" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Retry landings, name calling extensions, reserve refs" number="83">David Flanagan wants <code>feat/retry-landings</code> on <code>main</code></PageTitle>
		<div :class="styles.head">
			<h2 :class="styles.h2">20 files</h2>
			<span :class="styles.muted">815 lines added, 169 removed</span>
			<button type="button" :class="[textLink(), styles.end]">Side by side</button>
		</div>
		<ul :class="styles.files">
			<li v-for="f in diff.files" :key="f.area + f.path"><a href="#/pull" :class="styles.file" :aria-current="f.path === current ? 'true' : undefined"><span :class="styles.name">{{ f.path.split("/").at(-1) }}</span><span :class="styles.area">{{ f.area }}</span><span :class="styles.count">+{{ f.added }} −{{ f.removed }}</span></a></li>
		</ul>
		<section :class="styles.diff" aria-label="push_gate.rs">
			<div :class="styles.bar"><h2 :class="styles.path">push_gate.rs</h2><span :class="styles.where">crates/tartan/src</span><Button :icon="read ? 'check' : undefined" :aria-pressed="read" @click="read = !read">{{ read ? "Read" : "Mark as read" }}</Button></div>
			<DiffLines v-model:commenting="commenting" :lines="diff.lines" label="Changes to push_gate.rs">
				<template #comment="{ line, close }">
					<CommentBox v-model="draft" :label="`Comment on line ${line.new ?? line.old}`" placeholder="What should change here?" @submit="say">
						<template #actions><Button variant="ghost" @click="close">Cancel</Button><Button>Suggest a change</Button><Button>Keep for my review</Button></template>
					</CommentBox>
				</template>
			</DiffLines>
		</section>

		<template #tools><Tools /></template>
		<template #work>
			<LandPanel v-model:method="method" :checks="checks" :methods="methods" :armed="armed" @arm="arm(true)" @disarm="arm(false)" />
			<Section title="Why">
				<template #action><button type="button">Edit</button></template>
				<Prose>
					<p>An extension may leave the expected target of a branch update empty: the update then lands on the target as it is, and starts again up to five times when it moves meanwhile.</p>
					<p>A tool called by another extension reads that extension’s id as <code>caller</code> in its context. The forge itself refuses pushes to <code>refs/pulls/</code> and <code>refs/stacks/</code>.</p>
				</Prose>
			</Section>
			<Section title="Reviews">
				<template #action><button type="button">Ask someone</button></template>
				<p :class="styles.muted">None yet. One isn’t needed to land on main.</p>
			</Section>
			<Section title="Conversation">
				<Timeline>
					<TimelineEvent when="6 hours ago">David Flanagan opened this</TimelineEvent>
					<TimelineEvent when="5 hours ago">New commits, now at <RouterLink to="/pull">9f95f6d</RouterLink></TimelineEvent>
					<TimelineEvent when="4 hours ago">New commits, now at <RouterLink to="/pull">51024a6</RouterLink></TimelineEvent>
					<Comment v-for="(c, i) in said" :key="i" :author="{ name: 'David Flanagan' }" when="just now"><p>{{ c.text }}</p></Comment>
				</Timeline>
				<CommentBox hide-label :class="styles.box" @submit="say"><template #actions><Button>Close it</Button></template></CommentBox>
			</Section>
		</template>
	</Page>
</template>
