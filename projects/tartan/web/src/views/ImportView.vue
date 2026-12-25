<script setup lang="ts">
/**
 * By default a GitHub repository's branches and tags go into a
 * new repository; `?into=<group>` is where it goes (the top level when empty). With
 * `?issues=<repository path>`, a GitHub repository's issues, with their comments and labels, go
 * into that repository or its selected project. `?refresh=<repository path>` compares main
 * before offering a fast-forward. Only the job id and target go in the URL. The forge
 * runs the import as a job; this page starts it and follows it, and `?job=<id>` brings a
 * running import back after a reload.
 */
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Alert, Button, Checkbox, Field, Input, Spinner } from "../components/ds";
import { Icon } from "../components/ds/index.ts";
import PageHeader from "../components/ui/PageHeader.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import { hasRight } from "../lib/account.ts";
import { isNotFound } from "../lib/api.ts";
import { client } from "../lib/client.ts";
import { githubIssueNumbers, githubRepository, slugFromName } from "../lib/import.ts";
import { nodeLocation, projectLocation, splitPath } from "../lib/paths.ts";
import { slugProblem } from "../lib/slug.ts";
import { treeNav } from "../lib/tree-nav.ts";
import { notify } from "../lib/toast.ts";
import type { ImportJob, ImportPreview, ImportRequest, ImportStep } from "../lib/types.ts";

const route = useRoute();
const router = useRouter();

const queryText = (value: unknown) => (typeof value === "string" ? value : "");
const trimmed = (value: unknown) => queryText(value).replace(/^\/+|\/+$/g, "");
const issuesMode = computed(() => Boolean(trimmed(route.query.issues)));
const refreshMode = computed(() => !issuesMode.value && Boolean(trimmed(route.query.refresh)));
const target = computed(() => trimmed(issuesMode.value ? route.query.issues : route.query.refresh));
const project = computed(() => issuesMode.value ? queryText(route.query.project) || undefined : undefined);
const label = (path: string, name?: string) => name ? `${path} / ${name}` : path;
const locationOf = (path: string, name?: string) => {
	const { org, repo } = splitPath(path);
	return name ? projectLocation(org, repo, name) : nodeLocation(path);
};
const into = ref(trimmed(route.query.into));
const source = ref(githubRepository(queryText(route.query.repository)) ?? "");
const name = ref("");
const token = ref("");
const touched = ref(false);
const busy = ref(false);
const error = ref<unknown>();

const repository = computed(() => githubRepository(source.value));
const numbers = ref("");
const allIssues = ref<boolean | "indeterminate">(false);
const selection = computed(() => issuesMode.value && allIssues.value !== true ? githubIssueNumbers(numbers.value) : null);
const selectionRequired = computed(() => issuesMode.value && allIssues.value !== true);
const clearSelection = () => {
	numbers.value = "";
	allIssues.value = false;
	touched.value = false;
};
// A deliberate choice to import everything only applies to the original source and destination.
watch([repository, target, project, issuesMode], clearSelection, { flush: "sync" });
const suggested = computed(() => (repository.value ? slugFromName(repository.value.split("/")[1] ?? "") : ""));
const slug = computed(() => target.value ? splitPath(target.value).repo : name.value.trim() || suggested.value);
const prefix = computed(() => (into.value ? `${into.value}/` : ""));
const problems = computed(() => ({
	numbers: selectionRequired.value && !selection.value ? "Enter 1 to 25 distinct positive issue numbers or choose all issues." : null,
	source: repository.value ? null : source.value.trim() ? "Give owner/name or the repository's GitHub URL." : "Enter a GitHub repository.",
	name: target.value ? null : slug.value ? slugProblem(slug.value) : "Enter a name.",
}));
const invalid = computed(() => Object.values(problems.value).some(Boolean));

const preview = ref<ImportPreview>();
const current = computed(() => preview.value && preview.value.from === preview.value.to);
const submitLabel = computed(() => {
	if (issuesMode.value) {
		if (allIssues.value === true) return "Import all issues";
		const count = selection.value?.length;
		return count ? `Import ${count} ${count === 1 ? "issue" : "issues"}` : "Import selected issues";
	}
	if (!refreshMode.value) return "Import";
	if (current.value) return "Compare again";
	return preview.value ? "Fast-forward main" : "Compare main";
});
// Discard the confirmation on any edit, even if the values are later changed back.
let revision = 0;
watch([source, target, token, refreshMode, project, allIssues, numbers], () => {
	revision++;
	preview.value = undefined;
	error.value = undefined;
}, { flush: "sync" });

const job = ref<ImportJob | null>(null);
let timer: ReturnType<typeof setTimeout> | undefined;
let polling: AbortController | undefined;

const stop = () => {
	if (timer) clearTimeout(timer);
	polling?.abort();
	timer = undefined;
};
onBeforeUnmount(stop);

/** Why following stopped: the forge no longer knows the job. */
const LOST =
	"The forge no longer has this job. Check the repository for changes before retrying. You can compare main again safely.";

/** Consecutive failed polls; the page keeps trying, more slowly, and says so after a few. */
const misses = ref(0);
const MISSES_SHOWN = 3;

/** Follows `id` until it finishes. */
const follow = (id: string) => {
	stop();
	misses.value = 0;
	const poll = async () => {
		polling = new AbortController();
		try {
			const next = await client.getImport(id, polling.signal);
			misses.value = 0;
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
			if (isNotFound(cause) && job.value?.id === id) {
				// Jobs live in the gateway's memory: after a restart the job is gone, and what was
				// imported so far stays.
				const lost = job.value;
				job.value = {
					...lost,
					state: "failed",
					error: LOST,
					steps: lost.steps.map((step) => (step.state === "running" || step.state === "pending" ? { ...step, state: "skipped" } : step)),
				};
				return;
			}
			if (job.value?.id !== id) {
				error.value = cause;
				return;
			}
			// A dropped connection (a phone waking, a deploy) is not the end of the import.
			misses.value += 1;
			timer = setTimeout(poll, Math.min(1500 * 2 ** misses.value, 15_000));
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
	if (invalid.value || busy.value || !repository.value || !hasRight("admin")) return;
	const submitted = revision;
	busy.value = true;
	error.value = undefined;
	try {
		const request: ImportRequest = {
			repository: repository.value,
			into: target.value ? splitPath(target.value).org : into.value,
			slug: slug.value,
			project: project.value,
			issue_numbers: selection.value ?? undefined,
			code: !issuesMode.value,
			issues: issuesMode.value,
			token: token.value.trim() || undefined,
		};
		if (refreshMode.value) {
			if (!preview.value || current.value) {
				const result = await client.previewImport(request);
				if (submitted === revision) preview.value = result;
				return;
			}
			request.refresh = preview.value;
		}
		const started = await client.startImport(request);
		if (submitted !== revision) return;
		token.value = "";
		preview.value = undefined;
		job.value = started;
		if (!target.value) treeNav.invalidate(into.value);
		follow(started.id);
		await router.replace({ query: { ...route.query, job: started.id } });
	} catch (cause) {
		if (submitted === revision) {
			preview.value = undefined;
			error.value = cause;
		}
	} finally {
		busy.value = false;
	}
};

const again = () => {
	clearSelection();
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
	footer: css({ display: "flex", flexWrap: "wrap", justifyContent: "flex-end", gap: "2" }),
	compare: css({
		display: "grid", gap: "1.5", my: "2", overflowWrap: "anywhere", fontSize: "sm",
		"& dt": { fontWeight: "medium" }, "& code": { fontFamily: "mono", fontSize: "xs" },
	}),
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
	into: css({ fontSize: "sm", color: "fg.muted", "& code": { fontFamily: "mono", color: "fg.default" } }),
	actions: css({ display: "flex", flexWrap: "wrap", gap: "2", justifyContent: "flex-end" }),
};
</script>

<template>
	<PageHeader
		:title="issuesMode ? 'Import issues from GitHub' : refreshMode ? 'Refresh main from GitHub' : 'Import from GitHub'"
		:description="issuesMode
			? `Bring GitHub issues, comments and labels into ${label(target, project)}.`
			: refreshMode
				? `Compare ${target} with GitHub. Only main can change. Other branches, tags and issues stay in place.`
				: 'Bring a repository’s branches and tags into a new Tartan repository. Once it installs Issues, import its issues from the repository’s page.'"
	/>

	<div :class="styles.layout">
		<Alert v-if="!hasRight('admin')" tone="warning" title="Only forge owners can import">
			Ask an owner of this forge to import the repository for you.
		</Alert>

		<section v-if="job" :class="cardStyles.root" aria-labelledby="import-progress" data-testid="import-job">
			<div :class="cardStyles.header">
				<h2 id="import-progress" :class="cardStyles.title">{{ job.repository }} → {{ label(job.path, job.project) }}</h2>
			</div>
			<div :class="[cardStyles.body, styles.body]">
				<p v-if="job.issue_numbers" :class="styles.into">Selected issues · #{{ job.issue_numbers.join(", #") }}</p>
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
				<Alert v-else-if="misses >= MISSES_SHOWN" tone="warning" title="Can’t reach the forge">
					Still trying: the import goes on without this page.
				</Alert>
				<div :class="styles.actions">
					<Button variant="ghost" @click="again">Import another</Button>
					<Button v-if="job.state !== 'running' || job.code" variant="solid" icon="repo" :to="locationOf(job.path, job.project)">
						Open {{ label(job.path, job.project) }}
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
					<Input v-model="source" v-bind="field" :disabled="busy" placeholder="rawkode/tartan" mono autocomplete="off" icon="repo" autofocus />
				</Field>

				<template v-if="!target">
					<Field v-slot="field" label="Group" help="Where the repository goes; empty for the top level." optional>
						<Input v-model="into" v-bind="field" placeholder="acme" mono autocomplete="off" icon="org" />
					</Field>

					<Field
						v-slot="field"
						label="Name in Tartan"
						help="The new repository’s name; the GitHub name when left empty. A default branch with another name becomes main, which Tartan reads its configuration from."
						:error="touched ? problems.name : null"
					>
						<div :class="styles.control">
							<span v-if="prefix" :class="styles.prefix" data-prefix aria-hidden="true">{{ prefix }}</span>
							<Input v-model="name" v-bind="field" :placeholder="suggested || 'api'" mono autocomplete="off" />
						</div>
					</Field>
				</template>
				<template v-else-if="issuesMode">
					<Field
						v-if="selectionRequired"
						v-slot="field"
						label="GitHub issue numbers"
						help="Enter up to 25 numbers separated by commas or spaces. A missing issue or pull request stops the selection before import."
						:error="touched ? problems.numbers : null"
						required
					>
						<Input v-model="numbers" v-bind="field" :disabled="busy" name="issue_numbers" placeholder="#7, #42" mono autocomplete="off" />
					</Field>
					<Checkbox v-model="allIssues" :disabled="busy" label="Import all open and closed issues"
						:description="`Include every issue from the GitHub repository in ${label(target, project)}. Pull requests are skipped.`" />
					<p :class="styles.into">
						Issues keep their numbers, comments and supported labels. Existing numbers in
						<code>{{ label(target, project) }}</code> are skipped.
					</p>
				</template>
				<p v-else :class="styles.into">
					Tartan checks that GitHub main contains the current commit of <code>{{ target }}</code> before updating it.
					If the histories diverge, the refresh stops. A push to main evaluates the repository’s configuration and cuenv projects.
				</p>

				<Field
					v-slot="field"
					label="GitHub token"
					help="For a private repository, and GitHub’s higher rate limit for issues. Used for this import only, never stored."
					optional
				>
					<Input v-model="token" v-bind="field" :disabled="busy" type="password" placeholder="ghp_…" mono autocomplete="off" icon="key" />
				</Field>

				<Alert v-if="refreshMode && preview" data-testid="compare-main" :tone="current ? 'success' : 'info'"
					:title="current ? 'Main is up to date' : 'Review both commits'">
					<dl :class="styles.compare">
						<dt>Tartan · {{ preview.path }}</dt><dd><code>{{ preview.from }}</code></dd>
						<dt>GitHub · {{ preview.repository }}</dt><dd><code>{{ preview.to }}</code></dd>
					</dl>
					<p v-if="!current">Confirm to fetch the GitHub commit and check that this is a fast-forward.</p>
				</Alert>

				<ProblemAlert v-if="error" :error="error" compact no-retry />

				<div :class="styles.footer">
					<Button variant="ghost" :to="locationOf(target || into, project)">Cancel</Button>
					<Button type="submit" variant="solid" icon="download" :loading="busy" :disabled="!hasRight('admin')">{{ submitLabel }}</Button>
				</div>
			</div>
		</form>
	</div>
</template>
