<script setup lang="ts">
/**
 * Markdown of a specification, or, with `before`, what differs from it. Links to other files
 * open them at the commit being read, since they are relative to the file the text is from.
 */
import { computed } from "vue";
import { useRouter } from "vue-router";
import { css, cx } from "styled-system/css";
import { renderMarkdown } from "../../lib/markdown.ts";
import { renderMarkdownDiff } from "../../lib/markdown-diff.ts";
import { repoParams } from "../../lib/paths.ts";
import { prose } from "../ui/prose.ts";

const props = defineProps<{
	source: string;
	before?: string;
	/** The file the text is from. */
	file: { org: string; repo: string; sha: string; path: string };
}>();
const router = useRouter();

const html = computed(() => {
	const template = document.createElement("template");
	template.innerHTML = props.before === undefined ? renderMarkdown(props.source) : renderMarkdownDiff(props.before, props.source);
	const { org, repo, sha, path } = props.file;
	for (const link of template.content.querySelectorAll("a[href]")) {
		const href = link.getAttribute("href")!;
		if (/^([a-z][a-z0-9+.-]*:|\/|#)/i.test(href)) continue;
		const target = new URL(href, `http://file.invalid/${path}`);
		const rest = [sha, ...target.pathname.split("/").filter(Boolean).map(decodeURIComponent)];
		link.setAttribute("href", router.resolve({ name: "code-blob", params: { ...repoParams(org, repo), rest } }).href + target.hash);
	}
	return template.innerHTML;
});

const text = css({
	maxW: "80ch",
	"& ins": { bg: "success.subtle", textDecorationLine: "underline", textDecorationColor: "success.border", textUnderlineOffset: "3px", borderRadius: "xs" },
	"& del": { bg: "danger.subtle", textDecorationLine: "line-through", textDecorationColor: "danger.fg", borderRadius: "xs" },
	"& .diff-added": { bg: "success.subtle", boxShadow: "-3px 0 0 token(colors.success.border)" },
	"& .diff-removed": { bg: "danger.subtle", boxShadow: "-3px 0 0 token(colors.danger.border)", textDecorationLine: "line-through", textDecorationColor: "danger.border" },
	"& .diff-changed": { bg: "warning.subtle" },
	"& table": { display: "block", overflowX: "auto", maxW: "full" },
});
</script>

<template>
	<!-- eslint-disable-next-line vue/no-v-html -- sanitised by DOMPurify in both renderers -->
	<div v-if="props.source.trim() || props.before?.trim()" :class="cx(prose, text)" v-html="html" />
</template>
