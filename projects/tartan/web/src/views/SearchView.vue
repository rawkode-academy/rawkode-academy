<script setup lang="ts">
/**
 * Searches a repository's files at one commit: the paths that contain the query, then the
 * lines. `?q=` is the query and `?ref=` the branch, tag or commit (the head by default); the
 * forge reads the commit itself, so the search names the commit `ref` resolved to.
 * Matching is case-insensitive unless the query has an upper-case letter.
 */
import { computed, ref, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { button, card, field } from "styled-system/recipes";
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

const cardStyles = card();
const styles = {
	bar: css({ display: "flex", alignItems: "center", gap: "3", mb: "4", flexWrap: "wrap" }),
	form: css({ display: "flex", gap: "2", flex: "1", minW: "64" }),
	field: css({ flex: "1" }),
	heading: css({ display: "flex", alignItems: "baseline", gap: "2", fontSize: "sm", fontWeight: "semibold", color: "fg.muted", mt: "5", mb: "2" }),
	count: css({ fontWeight: "normal" }),
	pathRow: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: "4",
		py: "2",
		fontFamily: "mono",
		fontSize: "sm",
		"& + &": { borderTopWidth: "1px", borderColor: "border.default" },
		_hover: { bg: "bg.subtle" },
	}),
	file: css({ mb: "3" }),
	fileHead: css({ display: "flex", alignItems: "center", gap: "2", px: "4", py: "2", fontFamily: "mono", fontSize: "sm", fontWeight: "semibold", borderBottomWidth: "1px", borderColor: "border.default", bg: "bg.subtle" }),
	line: css({
		display: "grid",
		gridTemplateColumns: "4rem minmax(0, 1fr)",
		fontFamily: "mono",
		fontSize: "sm",
		_hover: { bg: "bg.subtle" },
	}),
	lineNo: css({ textAlign: "right", pr: "3", color: "fg.subtle", userSelect: "none", _hover: { color: "accent.fg" } }),
	text: css({ whiteSpace: "pre", overflow: "hidden", textOverflow: "ellipsis" }),
	hit: css({ bg: "warning.subtle", color: "fg.default", borderRadius: "sm" }),
	meta: css({ fontSize: "sm", color: "fg.muted" }),
	more: css({ display: "flex", justifyContent: "center", py: "2" }),
};
</script>

<template>
	<div>
		<div :class="styles.bar">
			<RefPicker v-if="headName" :org="org" :repo="repo" :current="headName" @select="switchRef" />
			<form :class="styles.form" role="search" @submit.prevent="submit">
				<input
					v-model="draft"
					:class="[field(), styles.field]"
					type="search"
					name="q"
					maxlength="200"
					placeholder="Search file names and contents"
					aria-label="Search the code"
					autofocus
				/>
				<button type="submit" :class="button({ variant: 'solid' })"><Icon name="search" :size="14" /> Search</button>
			</form>
			<Id v-if="at.data.value" :value="at.data.value.sha" :chars="8" muted />
		</div>

		<ProblemAlert v-if="at.error.value || found.error.value" :error="at.error.value ?? found.error.value" @retry="found.reload()" />
		<EmptyState v-else-if="!q" icon="search" title="Search the code" description="Find files by name and lines by their text, at any branch, tag or commit." />
		<Skeleton v-else-if="!found.data.value" :rows="6" />
		<EmptyState v-else-if="nothing" icon="search" title="Nothing found" :description="`No file name or line contains “${q}”.`" />
		<template v-else>
			<p v-if="found.data.value.truncated" :class="styles.meta" data-testid="search-truncated">
				The search stopped early: the repository is large, so some results are missing. Try a longer query.
			</p>
			<section v-if="found.data.value.paths.length" aria-label="Files">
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
						<button type="button" :class="button({ variant: 'ghost', size: 'sm' })" @click="allPaths = true">
							Show all {{ found.data.value.paths.length }} files
						</button>
					</div>
				</div>
			</section>
			<section v-if="files.length" aria-label="Lines">
				<h2 :class="styles.heading">Lines <span :class="styles.count">{{ found.data.value.matches.length }}</span></h2>
				<article v-for="file in files" :key="file.path" :class="[cardStyles.root, styles.file]" data-testid="search-file">
					<RouterLink :to="blobLink(file.path)" :class="styles.fileHead">{{ file.path }}</RouterLink>
					<div v-for="match in file.matches" :key="match.line" :class="styles.line" data-testid="search-line">
						<RouterLink :to="blobLink(file.path, match.line)" :class="styles.lineNo" :aria-label="`${file.path} line ${match.line}`">{{ match.line }}</RouterLink>
						<span :class="styles.text">
							<template v-for="(part, i) in highlight(match.text, q)" :key="i">
								<mark v-if="part.hit" :class="styles.hit">{{ part.text }}</mark><template v-else>{{ part.text }}</template>
							</template>
						</span>
					</div>
				</article>
			</section>
		</template>
	</div>
</template>
