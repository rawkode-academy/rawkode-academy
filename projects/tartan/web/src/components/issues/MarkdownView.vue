<script setup lang="ts">
/** Sanitised Markdown, styled for reading. */
import { computed, inject, ref, watch } from "vue";
import { signedIn } from "../../lib/account.ts";
import { client } from "../../lib/client.ts";
import { linkIssueReferences } from "../../lib/issue-references.ts";
import { joinPath } from "../../lib/paths.ts";
import { repoContextKey } from "../../lib/repo-context.ts";
import { settings } from "../../lib/settings.ts";
import { css } from "styled-system/css";
import { renderMarkdown } from "../../lib/markdown.ts";
import { prose } from "../ui/prose.ts";

const props = defineProps<{ source: string; empty?: string }>();
const repo = inject(repoContextKey, null);
const path = computed(() => repo ? joinPath(repo.org.value, repo.repo.value) : "");
const html = ref("");
watch([() => props.source, path, signedIn, () => settings.sandbox], ([source, path], _, cleanup) => {
	const original = renderMarkdown(source);
	html.value = original;
	if (!path || !/[A-Z][A-Z0-9]{0,9}-[1-9]/.test(source)) return;
	const controller = new AbortController();
	cleanup(() => controller.abort());
	void linkIssueReferences(original, path, client.issueReferences, controller.signal).then((linked) => {
		if (!controller.signal.aborted) html.value = linked;
	});
}, { immediate: true, flush: "sync" });

const muted = css({ color: "fg.subtle", fontStyle: "italic" });
</script>

<template>
	<!-- eslint-disable-next-line vue/no-v-html -- sanitised by DOMPurify in renderMarkdown -->
	<div v-if="props.source.trim()" :class="prose" v-html="html" />
	<p v-else :class="muted">{{ props.empty ?? "Nothing written yet." }}</p>
</template>
