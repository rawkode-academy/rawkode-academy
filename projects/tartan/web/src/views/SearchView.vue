<script setup lang="ts">
/**
 * Searches a repository's files at one commit: the paths that contain the query, then the
 * lines. `?q=` is the query and `?ref=` the branch, tag or commit (the head by default); the
 * forge reads the commit itself, so the search names the commit `ref` resolved to.
 * Matching is case-insensitive unless the query has an upper-case letter.
 */
import { computed, ref, useId, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { card } from "styled-system/recipes";
import { Alert, Button, Input } from "../components/ds/index.ts";
import RefPicker from "../components/code/RefPicker.vue";
import EmptyState from "../components/ui/EmptyState.vue";
import Icon from "../components/ui/Icon.vue";
import Id from "../components/ui/Id.vue";
import ProblemAlert from "../components/ui/ProblemAlert.vue";
import Skeleton from "../components/ui/Skeleton.vue";
import { client } from "../lib/client.ts";
import { byFile, highlight } from "../lib/code.ts";
import { useRepo } from "../lib/repo-context.ts";
import { useResource } from "../lib/resource.ts";
import { repoParams } from "../lib/paths.ts";

/** Paths shown before "Show all". */
const PATHS = 12;

const { org, repo } = useRepo();
const route = useRoute();
const router = useRouter();

const q = computed(() => (typeof route.query.q === "string" ? route.query.q : ""));
const refName = computed(() => (typeof route.query.ref === "string" ? route.query.ref : ""));
const draft = ref(q.value);
watch(q, (value) => (draft.value = value));

const at = useResource((signal) => client.code.resolve(org.value, repo.value, refName.value, signal), [org, repo, refName]);
const found = useResource(async (signal) => {
	const sha = at.data.value?.sha;
	if (!sha || !q.value) return null;
	return client.code.search(org.value, repo.value, sha, q.value, signal);
}, [org, repo, () => at.data.value?.sha, q]);

const allPaths = ref(false);
watch(q, () => (allPaths.value = false));
const paths = computed(() => {
	const list = found.data.value?.paths ?? [];
	return allPaths.value ? list : list.slice(0, PATHS);
});
const files = computed(() => byFile(found.data.value?.matches ?? []));
const nothing = computed(() => found.data.value && found.data.value.paths.length === 0 && found.data.value.matches.length === 0);

const submit = () => {
	const value = draft.value.trim();
	void router.push({ query: { ...route.query, q: value || undefined } });
};
const switchRef = (name: string) => void router.push({ query: { ...route.query, ref: name } });
const blobLink = (path: string, line?: number) => ({
	name: "code-blob",
	params: { ...repoParams(org.value, repo.value), rest: [at.data.value?.sha ?? "", ...path.split("/")] },
	query: line ? { L: String(line) } : {},
});
const headName = computed(() => refName.value || at.data.value?.ref || "");

const searchId = useId();
const cardStyles = card();
const styles = {
	bar: css({ display: "flex", alignItems: "center", gap: "3", mb: "6", flexWrap: "wrap" }),
	form: css({ display: "flex", gap: "2", flex: "1 1 20rem", minW: 0 }),
	field: css({ flex: "1", minW: 0 }),
	at: css({ fontSize: "sm", color: "fg.subtle", display: "inline-flex", alignItems: "center", gap: "1.5" }),
	hidden: css({ srOnly: true }),
	sections: css({ display: "grid", gap: "8" }),
	section: css({ display: "grid", gap: "3" }),
	heading: css({ display: "flex", alignItems: "center", gap: "2", fontSize: "md", fontWeight: "semibold", color: "fg.default" }),
	count: css({ color: "fg.subtle", fontWeight: "normal", fontSize: "sm", fontVariantNumeric: "tabular-nums" }),
	pathRow: css({
		display: "flex",
		alignItems: "center",
		gap: "2.5",
		px: "5",
		h: "10",
		fontFamily: "mono",
		fontSize: "sm",
		color: "fg.default",
		"& + &": { borderTopWidth: "1px", borderColor: "border.subtle" },
		"& svg": { color: "fg.subtle", flexShrink: 0 },
		_hover: { bg: "bg.hover", color: "accent.fg" },
	}),
	files: css({ display: "grid", gap: "3" }),
	fileHead: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: "5",
		h: "10",
		fontFamily: "mono",
		fontSize: "sm",
		fontWeight: "semibold",
		color: "fg.default",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		"& svg": { color: "fg.subtle" },
		_hover: { color: "accent.fg" },
	}),
	lines: css({ py: "1.5", overflowX: "auto" }),
	line: css({
		display: "grid",
		gridTemplateColumns: "4.5rem minmax(0, 1fr)",
		fontFamily: "mono",
		fontSize: "sm",
		lineHeight: "relaxed",
		_hover: { bg: "bg.hover" },
	}),
	lineNo: css({ textAlign: "right", pr: "4", color: "fg.subtle", userSelect: "none", fontVariantNumeric: "tabular-nums", _hover: { color: "accent.fg" } }),
	text: css({ whiteSpace: "pre", overflow: "hidden", textOverflow: "ellipsis", pr: "4" }),
	hit: css({ bg: "warning.subtle", color: "fg.default", borderRadius: "sm", boxShadow: "0 0 0 1px token(colors.warning.border)" }),
	meta: css({ fontSize: "sm", color: "fg.muted" }),
	more: css({ display: "flex", justifyContent: "center", py: "2", borderTopWidth: "1px", borderColor: "border.subtle" }),
};
</script>

<template>
	<div>
		<div :class="styles.bar">
			<RefPicker v-if="headName" :org="org" :repo="repo" :current="headName" @select="switchRef" />
			<form :class="styles.form" role="search" @submit.prevent="submit">
				<label :for="searchId" :class="styles.hidden">Search the code</label>
				<Input
					:id="searchId"
					v-model="draft"
					:class="styles.field"
					type="search"
					name="q"
					icon="search"
					:maxlength="200"
					placeholder="Search file names and contents"
					autofocus
				/>
				<Button type="submit" variant="solid">Search</Button>
			</form>
			<span v-if="at.data.value" :class="styles.at" title="The commit searched">
				<Icon name="change" :size="13" /><Id :value="at.data.value.sha" :chars="7" bare muted />
			</span>
		</div>

		<ProblemAlert v-if="at.error.value || found.error.value" :error="at.error.value ?? found.error.value" @retry="found.reload()" />
		<EmptyState v-else-if="!q" icon="search" title="Search the code" description="Find files by name and lines by their text, at any branch, tag or commit." />
		<Skeleton v-else-if="!found.data.value" :rows="6" />
		<EmptyState v-else-if="nothing" icon="search" title="Nothing found" :description="`No file name or line contains “${q}”.`" />
		<div v-else :class="styles.sections">
			<Alert v-if="found.data.value.truncated" tone="warning" data-testid="search-truncated">
				The search stopped early: the repository is large, so some results are missing. Try a longer query.
			</Alert>
			<section v-if="found.data.value.paths.length" :class="styles.section" aria-label="Files">
				<h2 :class="styles.heading">Files <span :class="styles.count">{{ found.data.value.paths.length }}</span></h2>
				<div :class="cardStyles.root">
					<RouterLink v-for="path in paths" :key="path" :to="blobLink(path)" :class="styles.pathRow" data-testid="search-path">
						<Icon name="file" :size="14" />
						<span>
							<template v-for="(part, i) in highlight(path, q)" :key="i">
								<mark v-if="part.hit" :class="styles.hit">{{ part.text }}</mark><template v-else>{{ part.text }}</template>
							</template>
						</span>
					</RouterLink>
					<div v-if="!allPaths && found.data.value.paths.length > PATHS" :class="styles.more">
						<Button variant="ghost" size="sm" @click="allPaths = true">
							Show all {{ found.data.value.paths.length }} files
						</Button>
					</div>
				</div>
			</section>
			<section v-if="files.length" :class="styles.section" aria-label="Lines">
				<h2 :class="styles.heading">Lines <span :class="styles.count">{{ found.data.value.matches.length }}</span></h2>
				<div :class="styles.files">
					<article v-for="file in files" :key="file.path" :class="cardStyles.root" data-testid="search-file">
						<RouterLink :to="blobLink(file.path)" :class="styles.fileHead">{{ file.path }}</RouterLink>
						<div :class="styles.lines">
							<div v-for="match in file.matches" :key="match.line" :class="styles.line" data-testid="search-line">
								<RouterLink :to="blobLink(file.path, match.line)" :class="styles.lineNo" :aria-label="`${file.path} line ${match.line}`">{{ match.line }}</RouterLink>
								<span :class="styles.text">
									<template v-for="(part, i) in highlight(match.text, q)" :key="i">
										<mark v-if="part.hit" :class="styles.hit">{{ part.text }}</mark><template v-else>{{ part.text }}</template>
									</template>
								</span>
							</div>
						</div>
					</article>
				</div>
			</section>
		</div>
	</div>
</template>
