<script setup lang="ts">
/**
 * Importing a repository from GitHub: its branches and tags, and its issues with their comments
 * and labels. The forge runs the import as a job; this page starts it and follows it, and
 * `?job=<id>` brings a running import back after a reload. `?into=<group>` is where the new
 * repository goes (the top level when empty).
 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Alert, Button, Checkbox, Field, Input, Spinner } from "../components/ds";
import Icon from "../components/ui/Icon.vue";
import PageHeader from "../components/ui/PageHeader.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { hasRight } from "../lib/account.ts";
import { client } from "../lib/client.ts";
import { githubRepository, slugFromName } from "../lib/import.ts";
import { nodeLocation } from "../lib/paths.ts";
import { slugProblem } from "../lib/slug.ts";
import { treeNav } from "../lib/tree-nav.ts";
import { notify } from "../lib/toast.ts";
import type { ImportJob, ImportStep } from "../lib/types.ts";

const route = useRoute();
const router = useRouter();

const queryText = (value: unknown) => (typeof value === "string" ? value : "");
const into = ref(queryText(route.query.into).replace(/^\/+|\/+$/g, ""));
const source = ref("");
const name = ref("");
const code = ref(true);
const issues = ref(true);
const token = ref("");
const touched = ref(false);
const busy = ref(false);
const error = ref<unknown>();

const repository = computed(() => githubRepository(source.value));
const suggested = computed(() => (repository.value ? slugFromName(repository.value.split("/")[1] ?? "") : ""));
const slug = computed(() => name.value.trim() || suggested.value);
const prefix = computed(() => (into.value ? `${into.value}/` : ""));
const problems = computed(() => ({
	source: repository.value ? null : source.value.trim() ? "Give owner/name or the repository's GitHub URL." : "Enter a GitHub repository.",
	name: slug.value ? slugProblem(slug.value) : "Enter a name.",
	what: code.value || issues.value ? null : "Choose code, issues or both.",
}));
const invalid = computed(() => Object.values(problems.value).some(Boolean));

const job = ref<ImportJob | null>(null);
let timer: ReturnType<typeof setTimeout> | undefined;
let polling: AbortController | undefined;

const stop = () => {
	if (timer) clearTimeout(timer);
	polling?.abort();
	timer = undefined;
};
onBeforeUnmount(stop);

/** Follows `id` until it finishes. */
const follow = (id: string) => {
	stop();
	const poll = async () => {
		polling = new AbortController();
		try {
			const next = await client.getImport(id, polling.signal);
			const was = job.value?.state;
			job.value = next;
			if (next.state === "running") {
				timer = setTimeout(poll, 1500);
			} else if (was === "running") {
				treeNav.invalidate(next.path.split("/").slice(0, -1).join("/"));
				notify(next.state === "done" ? `Imported ${next.repository}` : `The import of ${next.repository} stopped`, next.state === "done" ? "success" : "danger");
			}
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === "AbortError") return;
			error.value = cause;
		}
	};
	void poll();
};

watch(
	() => route.query.job,
	(id) => {
		if (typeof id === "string" && id !== job.value?.id) follow(id);
		if (!id) {
			stop();
			job.value = null;
		}
	},
	{ immediate: true },
);

const onSubmit = async () => {
	touched.value = true;
	if (invalid.value || busy.value || !repository.value) return;
	busy.value = true;
	error.value = undefined;
	try {
		const started = await client.startImport({
			repository: repository.value,
			into: into.value,
			slug: slug.value,
			code: code.value,
			issues: issues.value,
			token: token.value.trim() || undefined,
		});
		token.value = "";
		job.value = started;
		if (code.value) treeNav.invalidate(into.value);
		follow(started.id);
		await router.replace({ query: { ...route.query, job: started.id } });
	} catch (cause) {
		error.value = cause;
	} finally {
		busy.value = false;
	}
};

const again = () => {
	const { job: _job, ...rest } = route.query;
	void router.replace({ query: rest });
};

const STEP_ICON: Record<Exclude<ImportStep["state"], "running">, "check" | "x" | "minus" | "circle-dashed"> = {
	done: "check",
	failed: "x",
	skipped: "minus",
	pending: "circle-dashed",
};

const cardStyles = card();
const styles = {
	layout: css({ display: "grid", gap: "6", maxW: "2xl" }),
	body: css({ display: "grid", gap: "5" }),
	control: css({
		display: "flex",
		alignItems: "stretch",
		w: "full",
		"& > :last-child": { flex: 1, minW: 0 },
		"&:has([data-prefix]) input": { borderTopLeftRadius: "0", borderBottomLeftRadius: "0" },
	}),
	prefix: css({
		display: "inline-flex",
		alignItems: "center",
		px: "3",
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.muted",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderRightWidth: "0",
		borderColor: "border.default",
		borderLeftRadius: "md",
		whiteSpace: "nowrap",
		maxW: "50%",
		overflow: "hidden",
		textOverflow: "ellipsis",
	}),
	choices: css({ display: "grid", gap: "3" }),
	legend: css({ fontWeight: "medium", fontSize: "md", color: "fg.default", mb: "2" }),
	err: css({ fontSize: "sm", color: "danger.fg" }),
	footer: css({ display: "flex", justifyContent: "flex-end", gap: "2" }),
	steps: css({ display: "grid", gap: "3" }),
	step: css({ display: "flex", gap: "3", alignItems: "flex-start" }),
	stepIcon: css({
		display: "inline-flex",
		alignItems: "center",
		justifyContent: "center",
		flexShrink: 0,
		w: "6",
		h: "6",
		borderRadius: "full",
		bg: "bg.subtle",
		color: "fg.muted",
		"&[data-state=done]": { bg: "success.subtle", color: "success.fg" },
		"&[data-state=failed]": { bg: "danger.subtle", color: "danger.fg" },
		"&[data-state=running]": { bg: "accent.subtle", color: "accent.fg" },
	}),
	stepText: css({ display: "grid", gap: "0.5", minW: 0 }),
	stepTitle: css({ fontWeight: "medium", color: "fg.default" }),
	stepDetail: css({ fontSize: "sm", color: "fg.muted", overflowWrap: "anywhere" }),
	actions: css({ display: "flex", flexWrap: "wrap", gap: "2", justifyContent: "flex-end" }),
};
</script>

<template>
	<PageHeader
		title="Import from GitHub"
		description="Bring a repository's branches and tags, and its issues with their comments and labels, into Tartan."
	/>

	<div :class="styles.layout">
		<Alert v-if="!hasRight('admin')" tone="warning" title="Only forge owners can import">
			Ask an owner of this forge to import the repository for you.
		</Alert>

		<section v-if="job" :class="cardStyles.root" aria-labelledby="import-progress" data-testid="import-job">
			<div :class="cardStyles.header">
				<h2 id="import-progress" :class="cardStyles.title">{{ job.repository }} → {{ job.path }}</h2>
			</div>
			<div :class="[cardStyles.body, styles.body]">
				<ol :class="styles.steps" aria-live="polite">
					<li v-for="step in job.steps" :key="step.id" :class="styles.step" :data-testid="`import-step-${step.id}`" :data-state="step.state">
						<span :class="styles.stepIcon" :data-state="step.state" :aria-label="step.state">
							<Spinner v-if="step.state === 'running'" size="sm" />
							<Icon v-else :name="STEP_ICON[step.state]" :size="14" />
						</span>
						<span :class="styles.stepText">
							<span :class="styles.stepTitle">{{ step.title }}</span>
							<span v-if="step.detail" :class="styles.stepDetail">{{ step.detail }}</span>
						</span>
					</li>
				</ol>
				<Alert v-if="job.state === 'failed'" tone="danger" title="The import stopped">{{ job.error }}</Alert>
				<div :class="styles.actions">
					<Button variant="ghost" @click="again">Import another</Button>
					<Button v-if="job.state !== 'running' || job.code" variant="solid" icon="repo" :to="nodeLocation(job.path)">
						Open {{ job.path }}
					</Button>
				</div>
			</div>
		</section>

		<form v-else :class="cardStyles.root" novalidate @submit.prevent="onSubmit">
			<div :class="[cardStyles.body, styles.body]">
				<Field
					v-slot="field"
					label="GitHub repository"
					help="owner/name, or the repository's URL."
					:error="touched ? problems.source : null"
					required
				>
					<Input v-model="source" v-bind="field" placeholder="rawkode/tartan" mono autocomplete="off" icon="repo" autofocus />
				</Field>

				<Field v-slot="field" label="Group" help="Where the repository goes; empty for the top level." optional>
					<Input v-model="into" v-bind="field" placeholder="acme" mono autocomplete="off" icon="org" />
				</Field>

				<Field
					v-slot="field"
					:label="code ? 'Name in Tartan' : 'Existing repository'"
					:help="code ? 'The new repository’s name; the GitHub name when left empty.' : 'Issues go into this repository, which must install Issues.'"
					:error="touched ? problems.name : null"
				>
					<div :class="styles.control">
						<span v-if="prefix" :class="styles.prefix" data-prefix aria-hidden="true">{{ prefix }}</span>
						<Input v-model="name" v-bind="field" :placeholder="suggested || 'api'" mono autocomplete="off" />
					</div>
				</Field>

				<fieldset :class="styles.choices">
					<legend :class="styles.legend">What to import</legend>
					<Checkbox
						v-model="code"
						label="Code"
						description="Every branch and tag into a new repository. A default branch with another name becomes main, which Tartan reads its configuration from."
					/>
					<Checkbox
						v-model="issues"
						label="Issues"
						description="Open and closed issues with their numbers, comments and labels; pull requests stay on GitHub. Without a tartan.cue, one installing Issues is committed for you."
					/>
					<p v-if="touched && problems.what" :class="styles.err" role="alert">{{ problems.what }}</p>
				</fieldset>

				<Field
					v-slot="field"
					label="GitHub token"
					help="For a private repository, and GitHub’s higher rate limit for issues. Used for this import only, never stored."
					optional
				>
					<Input v-model="token" v-bind="field" type="password" placeholder="ghp_…" mono autocomplete="off" icon="key" />
				</Field>

				<ProblemAlert v-if="error" :error="error" compact no-retry />

				<div :class="styles.footer">
					<Button variant="ghost" :to="nodeLocation(into)">Cancel</Button>
					<Button type="submit" variant="solid" icon="download" :loading="busy" :disabled="!hasRight('admin')">Import</Button>
				</div>
			</div>
		</form>
	</div>
</template>
