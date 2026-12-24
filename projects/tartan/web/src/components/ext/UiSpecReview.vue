<script setup lang="ts">
/**
 * A `specReview`: the OpenSpec change that a pull request proposes, in reading order. Its
 * requirements are compared with the current specifications, and when the change was already
 * there, everything is compared with how it was. Whatever doesn't follow OpenSpec's format is
 * shown as the Markdown it is.
 *
 * With a `reviewDraft` of the same pull request on the page, its decisions take answers and its
 * parts comments, and a reader who reviewed it before starts with what changed since.
 */
import { computed, ref, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import { css } from "styled-system/css";
import { client, registry } from "../../lib/client.ts";
import { basePath } from "../../lib/contributions.ts";
import { taskProgress } from "../../lib/markdown-library.ts";
import {
	capabilityOf,
	changeFolders,
	type ComparedRequirement,
	compareSections,
	compareVersions,
	compareWithCurrent,
	documentSections,
	type Mark,
	type OpenDecision,
	openDecisions,
	type Operation,
	parseDelta,
	sectionNamed,
	splitHeadings,
	unnumbered,
} from "../../lib/openspec.ts";
import { repoParams, scopeOf, unscope } from "../../lib/paths.ts";
import { pullChanged } from "../../lib/pulls.ts";
import { useResource } from "../../lib/resource.ts";
import { type Question, reviewSession } from "../../lib/review-draft.ts";
import { readChange } from "../../lib/spec-review.ts";
import type { NodeOf, SpecReviewRange, Tone } from "../../lib/tartan-ui.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import Icon from "../ui/Icon.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";
import { toneBadge } from "./nodes.ts";
import SpecAnswer from "./SpecAnswer.vue";
import SpecFold from "./SpecFold.vue";
import SpecNotes from "./SpecNotes.vue";
import SpecText from "./SpecText.vue";

const props = defineProps<{ node: NodeOf<"specReview"> }>();
const ui = useUiContext();
const route = useRoute();
const repo = computed(() => unscope(ui.repo).repo);

const pull = useResource(
	(signal) => ui.tool<SpecReviewRange>(props.node.tool, props.node.args ?? {}, signal),
	[() => ui.org, () => ui.repo, () => props.node.tool, () => JSON.stringify(props.node.args)],
);
const changed = useResource(
	async () => {
		const range = pull.data.value;
		return range ? pullChanged(ui.org, repo.value, { base_sha: range.base, head_sha: range.head }) : null;
	},
	[() => pull.data.value?.base, () => pull.data.value?.head],
);
const folders = computed(() => changeFolders(changed.data.value?.paths ?? []));
const folder = computed(() => folders.value.find((f) => f.path === route.query.change) ?? folders.value[0]);

/** The viewer's review, which the pull request's own page or a panel beside this may offer. */
const number = computed(() => props.node.args?.number);
const session = computed(() => (typeof number.value === "number" ? reviewSession(ui.org, repo.value, String(number.value)) : null));
/** What to compare with: the viewer's last review, where the pull request started, or nothing. */
type Since = "review" | "start" | "none";
const picked = ref<Since | null>(null);
/** The commit of the last review, unless that is where the pull request already is. */
const reviewed = computed(() => {
	const since = session.value?.node?.since;
	return since && since !== pull.data.value?.head ? since : null;
});
const forReview = computed(() => !!reviewed.value && (picked.value ?? "review") === "review");

const change = useResource(
	async (signal) => {
		const range = pull.data.value;
		const from = changed.data.value?.from;
		if (!range || !from || !folder.value) return null;
		const started = readChange(ui.org, repo.value, folder.value, { from, head: range.head }, signal);
		if (!forReview.value) return started;
		// A commit that was replaced may be gone, and a change may be newer than the review.
		const since = await readChange(ui.org, repo.value, folder.value, { from: reviewed.value!, head: range.head }, signal).catch(() => null);
		return since?.edited ? { ...since, sinceReview: true } : started;
	},
	[() => folder.value?.path, () => changed.data.value, () => (forReview.value ? reviewed.value : null)],
);
const loading = computed(() => pull.loading.value || changed.loading.value || change.loading.value);
const failed = computed(() => pull.error.value ?? changed.error.value ?? change.error.value);
const retry = () => (pull.error.value ? pull : changed.error.value ? changed : change).reload();

/** Files of the pull request that belong to no change. */
const elsewhere = computed(() => (changed.data.value?.paths ?? []).filter((path) => !folders.value.some((f) => path.startsWith(`${f.path}/`))));

// A change that was there before is read as an edit of it, until the reader asks for the whole.
watch(folder, () => (picked.value = null));
const sinceReview = computed(() => !!change.data.value && "sinceReview" in change.data.value);
const edits = computed(() => !!change.data.value?.edited && picked.value !== "none");
const edited = ref(false);
watch(() => change.data.value, (found) => {
	if (found && !("sinceReview" in found)) edited.value = found.edited;
});
const choices = computed(() => [
	{ since: "review" as const, text: "Since your last review", show: !!reviewed.value, on: edits.value && sinceReview.value },
	{ since: "start" as const, text: "What this pull request edits", show: edited.value, on: edits.value && !sinceReview.value },
	{ since: "none" as const, text: "The whole change", show: true, on: !edits.value },
].filter((choice) => choice.show));

const sideOf = (name: string) => change.data.value?.files.find((file) => file.name === name);
const sha = computed(() => (change.data.value?.removed ? changed.data.value?.from : pull.data.value?.head) ?? "");
const fileOf = (name: string) => ({ org: ui.org, repo: repo.value, sha: sha.value, path: `${folder.value?.path}/${name}` });
const codeLink = (path: string) => ({
	name: "code-blob",
	params: { ...repoParams(ui.org, repo.value), rest: [sha.value, ...path.split("/")] },
});

/** A document's sections, marked when the reader is looking at edits. */
const documentOf = (name: string) => {
	const file = sideOf(name);
	if (!file || typeof file.after !== "string") return null;
	const now = documentSections(file.after);
	const was = edits.value ? documentSections(file.before ?? "") : null;
	return {
		intro: { source: now.before, before: was?.before },
		sections: compareSections(now.sections, was?.sections),
	};
};
const proposal = computed(() => documentOf("proposal.md"));
const design = computed(() => documentOf("design.md"));
const tasks = computed(() => documentOf("tasks.md"));

const LEAD = ["Why", "What Changes"];
const lead = computed(() => LEAD.flatMap((title) => sectionNamed(proposal.value?.sections ?? [], title) ?? []) as NonNullable<typeof proposal.value>["sections"]);
const more = computed(() => proposal.value?.sections.filter((section) => !lead.value.includes(section)) ?? []);

const isOpen = (title: string) => /^open (decisions|questions)$/i.test(title);
const questions = computed(() =>
	(design.value?.sections ?? []).filter((section) => isOpen(section.title) && section.mark !== "gone").map((section) => {
		const was = section.before === undefined ? [] : openDecisions(section.before).decisions;
		const parsed = openDecisions(section.body);
		return {
			...section,
			...parsed,
			old: section.before === undefined ? undefined : openDecisions(section.before),
			decisions: parsed.decisions.map((decision) => ({ ...decision, was: was.find((old: OpenDecision) => old.question === decision.question) })),
		};
	})
);
const pathOf = (name: string) => `${folder.value?.path}/${name}`;
/** The decisions that wait for an answer, each with its place. */
const asked = (q: { title: string }, d: OpenDecision): Question => ({
	path: pathOf("design.md"),
	headings: [q.title],
	question: d.question,
	suggested: d.suggested,
});
watch(
	() => (session.value && change.data.value ? questions.value.flatMap((q) => q.decisions.map((d) => asked(q, d))) : null),
	(found) => {
		if (session.value && found) session.value.questions = found;
	},
	{ immediate: true },
);
const decisionCount = computed(() => questions.value.reduce((n, q) => n + q.decisions.length, 0));

/** The design's sections; those with headings of their own, such as `Decisions`, one part per heading. */
const designParts = computed(() =>
	(design.value?.sections ?? []).filter((section) => !isOpen(section.title) || section.mark === "gone").map((section) => {
		const now = splitHeadings(section.body, 3);
		if (now.sections.length < 2 || section.mark === "gone") return { section, intro: null, parts: [] };
		const was = section.before === undefined ? null : splitHeadings(section.before, 3);
		const old = section.mark === "new" ? undefined : was?.sections;
		return { section, intro: { source: now.before, before: was?.before }, parts: compareSections(now.sections, old) };
	})
);

const capabilities = computed(() => {
	const found = change.data.value;
	if (!found) return [];
	return found.files.flatMap((file) => {
		const capability = capabilityOf(file.name);
		if (!capability) return [];
		if (file.after === null || file.before === null) return [];
		const now = parseDelta(file.after ?? "");
		const was = parseDelta(file.before ?? "");
		const requirements = edits.value
			? compareVersions(now.requirements, was.requirements)
			: compareWithCurrent(now.requirements, found.current.get(capability) ?? []);
		if (!requirements.length && !now.other.length) return [];
		return [{ capability, name: file.name, requirements, other: now.other }];
	});
});
const requirements = computed(() => capabilities.value.flatMap((c) => c.requirements));

const OPERATIONS: Record<Operation, { label: string; tone: Tone }> = {
	added: { label: "Added", tone: "success" },
	modified: { label: "Changed", tone: "warning" },
	removed: { label: "Removed", tone: "danger" },
	renamed: { label: "Renamed", tone: "info" },
};
const summary = computed(() =>
	(Object.keys(OPERATIONS) as Operation[]).flatMap((operation) => {
		const n = requirements.value.filter((r) => r.operation === operation && r.mark !== "gone").length;
		return n ? [`${n} ${OPERATIONS[operation].label.toLowerCase()}`] : [];
	}).join(", ")
);
const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** What an edit did to a part, in words. */
const editNote = (mark: Mark) => !edits.value ? undefined : { new: "New here", changed: "Edited here", gone: "Taken out here", same: undefined }[mark ?? "same"];
const requirementNote = (r: ComparedRequirement) => editNote(r.mark) ?? (r.scenarios.length ? count(r.scenarios.length, "scenario") : undefined);
const startsOpen = (r: ComparedRequirement) => (edits.value ? r.mark !== "same" : r.operation === "modified");
/** Where the text is compared, the text it is compared with. */
const against = (part: { mark: Mark; before?: string; body?: string }) => (part.mark === "changed" ? part.before : undefined);
const SCENARIO: Record<string, string> = { new: "New", changed: "Changed", gone: "Taken out" };
/** A requirement that is removed or renamed is shown as it reads today. */
const today = (r: ComparedRequirement) => (r.operation === "removed" || r.operation === "renamed" ? r.before : undefined);

const progress = computed(() => taskProgress(typeof sideOf("tasks.md")?.after === "string" ? sideOf("tasks.md")!.after! : ""));
const taskNote = (body: string) => {
	const { done, total } = taskProgress(body);
	return total ? `${done} of ${total} done` : undefined;
};

/** Everything that no part above shows. */
const KNOWN = ["proposal.md", "design.md", "tasks.md"];
const others = computed(() =>
	(change.data.value?.files ?? []).filter((file) => {
		if (typeof file.after === "string" && KNOWN.includes(file.name)) return false;
		if (capabilityOf(file.name) && file.after !== null && file.before !== null && (file.after !== undefined || edits.value)) return false;
		return !(edits.value && file.after === file.before);
	}).map((file) => ({
		...file,
		text: /\.md$/i.test(file.name) && typeof file.after === "string" ? file.after : null,
		note: file.after === undefined ? "Deleted" : file.after === null ? "Binary or too large to show" : undefined,
	}))
);

// The change's page in the OpenSpec tab: the project's when the change is in one, else the repository's.
const projects = useResource(
	(signal) => (folder.value?.root ? client.listProjects(ui.org, repo.value, signal).catch(() => []) : Promise.resolve([])),
	[() => folder.value?.root],
);
const scope = computed(() => {
	const root = folder.value?.root;
	if (root === undefined) return null;
	const project = root ? projects.data.value?.find((p) => p.root === root) : null;
	return root && !project ? null : scopeOf(repo.value, project?.name);
});
watch(scope, (value) => value && void registry.ensure(ui.org, value), { immediate: true });
const tab = computed(() => {
	const listing = scope.value ? registry.get(ui.org, scope.value) : undefined;
	const range = pull.data.value;
	if (!folder.value || !range || change.data.value?.removed) return null;
	if (!listing?.contributions.some((c) => c.extension === ui.extension && c.slot === "repo.tab")) return null;
	const open = range.state === "open" || range.state === "draft";
	return {
		path: basePath(listing, ui.org, scope.value!, ui.extension),
		query: {
			collection: folder.value.path.slice(0, folder.value.path.lastIndexOf("/")),
			folder: folder.value.name,
			ref: open && !change.data.value?.edited ? range.ref : undefined,
		},
	};
});

const jumps = computed(() => [
	{ id: "spec-decisions", text: count(decisionCount.value, "open decision"), show: decisionCount.value > 0 },
	{ id: "spec-requirements", text: `Requirements: ${summary.value}`, show: summary.value !== "" },
	{ id: "spec-design", text: "Design", show: designParts.value.length > 0 },
	{ id: "spec-tasks", text: count(progress.value.total, "task"), show: progress.value.total > 0 },
].filter((jump) => jump.show));
const jump = (id: string) => {
	const target = document.getElementById(id);
	target?.scrollIntoView({ block: "start" });
	target?.focus({ preventScroll: true });
};
const label = (name: string) => name.replace(/^(\d{4}-\d{2}-\d{2})-/, "$1 · ").replace(/(?<!\d)-|-(?!\d)|_/g, " ");
const STATES: Record<string, { label: string; tone: Tone }> = {
	draft: { label: "Draft", tone: "muted" },
	open: { label: "Open", tone: "success" },
	merging: { label: "Landing", tone: "info" },
	merged: { label: "Landed", tone: "info" },
	closed: { label: "Closed", tone: "danger" },
};

const styles = {
	root: css({ display: "grid", gap: "8", gridTemplateColumns: "minmax(0, 1fr)", maxW: "4xl", fontSize: "md" }),
	head: css({ display: "grid", gap: "3" }),
	title: css({ fontSize: "2xl", fontWeight: "semibold", lineHeight: "tight", letterSpacing: "-0.01em", overflowWrap: "anywhere", textWrap: "balance" }),
	row: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "2", rowGap: "1.5" }),
	muted: css({ color: "fg.muted", overflowWrap: "anywhere" }),
	link: css({ color: "accent.fg", textDecoration: "underline", textUnderlineOffset: "2px", cursor: "pointer", borderRadius: "sm", focusRing: "outside", minH: { base: "8", md: "auto" }, display: "inline-flex", alignItems: "center", gap: "1" }),
	jumps: css({ display: "flex", flexWrap: "wrap", columnGap: "5", rowGap: "1" }),
	choice: css({
		px: "3",
		minH: { base: "10", md: "8" },
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		fontWeight: "medium",
		color: "fg.muted",
		cursor: "pointer",
		display: "inline-flex",
		alignItems: "center",
		focusRing: "outside",
		"&[aria-pressed=true], &[aria-current=true]": { bg: "accent.subtle", color: "accent.fg", borderColor: "accent.border" },
	}),
	part: css({ display: "grid", gap: "3", gridTemplateColumns: "minmax(0, 1fr)", scrollMarginTop: "20", outline: "none" }),
	h3: css({ fontSize: "xl", fontWeight: "semibold", letterSpacing: "-0.01em" }),
	h4: css({ fontSize: "md", fontWeight: "semibold", mt: "3" }),
	capability: css({ fontFamily: "mono", fontSize: "md", fontWeight: "semibold", mt: "3" }),
	folds: css({ borderBottomWidth: "1px", borderColor: "border.default" }),
	badge: css({ flexShrink: 0, alignSelf: "center" }),
	note: css({ display: "flex", gap: "2", alignItems: "baseline", color: "fg.muted", fontSize: "sm" }),
	scenario: css({ bg: "bg.subtle", borderRadius: "md", px: "4", py: "3", display: "grid", gap: "2", gridTemplateColumns: "minmax(0, 1fr)", "&[data-gone=true]": { opacity: 0.8 } }),
	scenarioTitle: css({ fontWeight: "semibold", display: "flex", flexWrap: "wrap", gap: "2", alignItems: "center" }),
	decision: css({ borderTopWidth: "1px", borderColor: "border.default", py: "4", display: "grid", gap: "2", gridTemplateColumns: "minmax(0, 1fr)" }),
	question: css({ fontWeight: "semibold", textWrap: "pretty" }),
	facts: css({
		display: "grid",
		gridTemplateColumns: { base: "minmax(0, 1fr)", sm: "6rem minmax(0, 1fr)" },
		columnGap: "4",
		rowGap: { base: "0.5", sm: "2" },
		"& dt": { color: "fg.muted" },
		"& dd": { mb: { base: "2", sm: "0" } },
	}),
};
</script>

<template>
	<ProblemAlert v-if="failed" :error="failed" @retry="retry()" />
	<Skeleton v-else-if="loading || !pull.data.value" :rows="6" />
	<p v-else-if="!folder" :class="styles.muted">
		This pull request changes no OpenSpec change{{ changed.data.value?.partial ? " in its newest 50 commits" : "" }}.
	</p>
	<article v-else-if="change.data.value" :class="styles.root" aria-label="Specification">
		<header :class="styles.head">
			<h2 :class="styles.title">{{ pull.data.value.title }}</h2>
			<div :class="[styles.row, styles.muted]">
				<span v-if="STATES[pull.data.value.state]" :class="toneBadge(STATES[pull.data.value.state]!.tone)">{{ STATES[pull.data.value.state]!.label }}</span>
				<span v-if="folders.length === 1">{{ label(folder.name) }}<template v-if="folder.root"> in <code>{{ folder.root }}</code></template></span>
				<RouterLink v-if="tab" :to="tab" :class="styles.link">Open in OpenSpec</RouterLink>
			</div>
			<nav v-if="folders.length > 1" :class="styles.row" aria-label="Changes in this pull request">
				<RouterLink
					v-for="f in folders"
					:key="f.path"
					:to="{ query: { ...route.query, change: f.path }, hash: route.hash }"
					:class="styles.choice"
					:aria-current="f === folder"
				>{{ label(f.name) }}</RouterLink>
			</nav>
			<div v-if="choices.length > 1" :class="styles.row" role="group" aria-label="What to show">
				<button v-for="c in choices" :key="c.since" type="button" :class="styles.choice" :aria-pressed="c.on" @click="picked = c.since">{{ c.text }}</button>
			</div>
			<nav v-if="jumps.length" :class="styles.jumps" aria-label="Parts">
				<button v-for="j in jumps" :key="j.id" type="button" :class="styles.link" @click="jump(j.id)">{{ j.text }}</button>
			</nav>
			<p v-if="elsewhere.length" :class="styles.note">
				<Icon name="file" :size="14" /> This pull request also changes {{ count(elsewhere.length, "file") }} outside the {{ folders.length > 1 ? "changes" : "change" }} shown here.
			</p>
			<p v-if="changed.data.value?.partial || change.data.value.partial" :class="styles.note">
				<Icon name="alert" :size="14" /> This pull request is too large to read whole, so something may be missing here.
			</p>
			<p v-if="change.data.value.removed" :class="styles.note">
				<Icon name="alert" :size="14" /> This pull request deletes the change.
			</p>
		</header>

		<section v-if="proposal" :class="styles.part" aria-label="Proposal">
			<SpecText :source="proposal.intro.source" :before="proposal.intro.before" :file="fileOf('proposal.md')" />
			<template v-for="section in lead" :key="section.title">
				<h3 :class="styles.h3">{{ section.title === "What Changes" ? "What changes" : section.title }}</h3>
				<SpecText :source="section.body" :before="against(section)" :file="fileOf('proposal.md')" />
				<SpecNotes :session="session" :path="pathOf('proposal.md')" :headings="[section.title]" />
			</template>
			<div v-if="more.length" :class="styles.folds">
				<SpecFold v-for="(section, i) in more" :key="i" :title="section.title" :note="editNote(section.mark)" :open="edits && section.mark !== 'same'">
					<SpecText :source="section.body" :before="against(section)" :file="fileOf('proposal.md')" />
					<SpecNotes :session="session" :path="pathOf('proposal.md')" :headings="[section.title]" />
				</SpecFold>
			</div>
		</section>

		<section v-if="questions.length" id="spec-decisions" :class="styles.part" tabindex="-1" aria-label="Open decisions">
			<template v-for="(q, i) in questions" :key="i">
				<h3 :class="styles.h3">{{ q.title }}</h3>
				<SpecText :source="q.before" :before="q.mark === 'changed' ? q.old?.before : undefined" :file="fileOf('design.md')" />
				<ol v-if="q.decisions.length" :class="styles.folds">
					<li v-for="(d, k) in q.decisions" :key="k" :class="styles.decision">
						<p :class="styles.question">{{ d.number ?? k + 1 }}. {{ d.question }}</p>
						<dl :class="styles.facts">
							<dt>Suggested</dt>
							<dd><SpecText :source="d.suggested" :before="d.was?.suggested" :file="fileOf('design.md')" /></dd>
							<dt>Why</dt>
							<dd><SpecText :source="d.why" :before="d.was?.why" :file="fileOf('design.md')" /></dd>
						</dl>
						<SpecAnswer :session="session" :question="asked(q, d)" />
					</li>
				</ol>
				<SpecText :source="q.after" :before="q.mark === 'changed' ? q.old?.after : undefined" :file="fileOf('design.md')" />
				<SpecNotes :session="session" :path="pathOf('design.md')" :headings="[q.title]" />
			</template>
		</section>

		<section v-if="capabilities.length" id="spec-requirements" :class="styles.part" tabindex="-1" aria-label="Requirements">
			<h3 :class="styles.h3">Requirements</h3>
			<p :class="styles.muted">{{ sinceReview && edits ? "Compared with the change as you last reviewed it." : edits ? "Compared with the change as it was." : "Compared with the current specifications." }}</p>
			<template v-for="c in capabilities" :key="c.name">
				<h4 :class="styles.capability">{{ c.capability }}</h4>
				<div v-if="c.requirements.length" :class="styles.folds">
					<SpecFold
						v-for="(r, i) in c.requirements"
						:key="`${edits}${i}`"
						:title="r.name"
						:note="requirementNote(r)"
						:open="startsOpen(r)"
					>
						<template #lead>
							<span :class="[toneBadge(OPERATIONS[r.operation].tone), styles.badge]">{{ OPERATIONS[r.operation].label }}</span>
						</template>
						<p v-if="r.from" :class="styles.muted">Called “{{ r.from }}” today.</p>
						<p v-if="r.missing" :class="styles.note">
							<Icon name="alert" :size="14" /> There is no current requirement of this name to compare with.
						</p>
						<SpecText :source="r.text" :before="against({ mark: r.mark, before: r.before })" :file="fileOf(c.name)" />
						<template v-if="!edits && today(r)">
							<p :class="styles.muted">As it reads today:</p>
							<SpecText :source="today(r)!" :file="fileOf(c.name)" />
						</template>
						<div v-for="(s, k) in r.scenarios" :key="k" :class="styles.scenario" :data-gone="s.mark === 'gone'">
							<p :class="styles.scenarioTitle">
								{{ s.name }}
								<span v-if="r.mark === 'changed' && s.mark && SCENARIO[s.mark]" :class="toneBadge(s.mark === 'new' ? 'success' : s.mark === 'gone' ? 'danger' : 'warning')">{{ SCENARIO[s.mark] }}</span>
							</p>
							<SpecText :source="s.body" :before="against(s)" :file="fileOf(c.name)" />
						</div>
						<SpecNotes :session="session" :path="pathOf(c.name)" :headings="[r.name]" />
					</SpecFold>
				</div>
				<template v-for="(o, i) in c.other" :key="`other-${i}`">
					<h5 v-if="o.title" :class="styles.h4">{{ o.title }}</h5>
					<p v-if="!o.known" :class="styles.note">
						<Icon name="alert" :size="14" /> This text doesn’t follow OpenSpec’s format, so it couldn’t be compared.
					</p>
					<SpecText :source="o.body" :file="fileOf(c.name)" />
				</template>
			</template>
		</section>

		<section v-if="design && (designParts.length || design.intro.source)" id="spec-design" :class="styles.part" tabindex="-1" aria-label="Design">
			<h3 :class="styles.h3">Design</h3>
			<SpecText :source="design.intro.source" :before="design.intro.before" :file="fileOf('design.md')" />
			<template v-for="(p, i) in designParts" :key="i">
				<template v-if="p.parts.length">
					<h4 :class="styles.h4">{{ p.section.title }}</h4>
					<SpecText :source="p.intro!.source" :before="p.intro!.before" :file="fileOf('design.md')" />
					<div :class="styles.folds">
						<SpecFold v-for="(part, k) in p.parts" :key="k" :title="part.title" :note="editNote(part.mark)" :group="edits ? undefined : 'spec-design'" :open="edits && part.mark !== 'same'">
							<SpecText :source="part.body" :before="against(part)" :file="fileOf('design.md')" />
							<SpecNotes :session="session" :path="pathOf('design.md')" :headings="[p.section.title, part.title]" />
						</SpecFold>
					</div>
				</template>
				<div v-else :class="styles.folds">
					<SpecFold :title="p.section.title" :note="editNote(p.section.mark)" :group="edits ? undefined : 'spec-design'" :open="edits && p.section.mark !== 'same'">
						<SpecText :source="p.section.body" :before="against(p.section)" :file="fileOf('design.md')" />
						<SpecNotes :session="session" :path="pathOf('design.md')" :headings="[p.section.title]" />
					</SpecFold>
				</div>
			</template>
		</section>

		<section v-if="tasks" id="spec-tasks" :class="styles.part" tabindex="-1" aria-label="Tasks">
			<h3 :class="styles.h3">Tasks</h3>
			<p :class="styles.muted">{{ progress.done }} of {{ progress.total }} done</p>
			<SpecText :source="tasks.intro.source" :before="tasks.intro.before" :file="fileOf('tasks.md')" />
			<div v-if="tasks.sections.length" :class="styles.folds">
				<SpecFold v-for="(section, i) in tasks.sections" :key="i" :title="unnumbered(section.title)" :note="editNote(section.mark) ?? taskNote(section.body)" :group="edits ? undefined : 'spec-tasks'" :open="edits && section.mark !== 'same'">
					<SpecText :source="section.body" :before="against(section)" :file="fileOf('tasks.md')" />
					<SpecNotes :session="session" :path="pathOf('tasks.md')" :headings="[section.title]" />
				</SpecFold>
			</div>
		</section>

		<section v-if="others.length" :class="styles.part" aria-label="Other files">
			<h3 :class="styles.h3">Other files</h3>
			<div :class="styles.folds">
				<template v-for="file in others" :key="file.name">
					<SpecFold v-if="file.text !== null" :title="file.name">
						<SpecText :source="file.text" :before="edits ? file.before ?? undefined : undefined" :file="fileOf(file.name)" />
					</SpecFold>
					<p v-else :class="[styles.row, css({ borderTopWidth: '1px', borderColor: 'border.default', py: '2.5' })]">
						<RouterLink v-if="file.after !== undefined || change.data.value.removed" :to="codeLink(`${folder.path}/${file.name}`)" :class="styles.link">{{ file.name }}</RouterLink>
						<span v-else>{{ file.name }}</span>
						<span v-if="file.note" :class="styles.muted">{{ file.note }}</span>
					</p>
				</template>
			</div>
		</section>
	</article>
</template>
