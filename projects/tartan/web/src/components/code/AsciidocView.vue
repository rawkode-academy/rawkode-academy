<script setup lang="ts">
/** An AsciiDoc document of the repository, with its includes read at the same commit. */
import { nextTick, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { css, cx } from "styled-system/css";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";
import { prose } from "../ui/prose.ts";
import { isNotFound } from "../../lib/api.ts";
import { renderAsciidoc } from "../../lib/asciidoc.ts";
import { client } from "../../lib/client.ts";
import { repoParams } from "../../lib/paths.ts";
import { useResource } from "../../lib/resource.ts";

const props = defineProps<{
	org: string;
	repo: string;
	at: { ref: string; sha: string };
	path: string;
	source?: string;
}>();
const route = useRoute();
const router = useRouter();

const html = useResource(async (signal) => {
	const { org, repo, at, path } = props;
	const read = async (file: string) => (await client.code.blob(org, repo, at.sha, file, signal)).contents;
	const source = props.source ?? (await read(path)) ?? "";
	return renderAsciidoc({
		source,
		path,
		read: (file) =>
			read(file).catch((error: unknown) => {
				if (isNotFound(error)) return undefined;
				throw error;
			}),
		link: (file) =>
			router.resolve({
				name: file ? "code-blob" : "code-tree",
				params: { ...repoParams(org, repo), rest: [at.ref, ...file.split("/").filter(Boolean)] },
			}).href,
		raw: (file) => client.code.rawUrl(org, repo, at.sha, file),
	});
}, [() => props.org, () => props.repo, () => props.at.ref, () => props.at.sha, () => props.path, () => props.source]);

const root = ref<HTMLElement>();
const showSpot = (hash: string) => {
	const id = decodeURIComponent(hash.slice(1));
	const spot = [...(root.value?.querySelectorAll("[id]") ?? [])].find((el) => el.id === id);
	spot?.scrollIntoView();
};
watch([html.data, () => route.hash], ([, hash]) => {
	if (hash) void nextTick(() => showSpot(hash));
});

/** Follows links into the repository without reloading the app. */
const follow = (event: MouseEvent) => {
	if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
	const link = (event.target as Element).closest("a[href]");
	const href = link?.getAttribute("href");
	if (!link || !href) return;
	if (href.startsWith("#")) {
		event.preventDefault();
		if (href === route.hash) showSpot(href);
		else void router.push({ path: route.path, query: route.query, hash: href });
	} else if (link.hasAttribute("data-repo-link")) {
		event.preventDefault();
		void router.push(href);
	}
};

const document = css({
	// Keeps whatever a document positions inside the document.
	contain: "layout",
	// Clear of the header when the page jumps to it.
	"& [id]": { scrollMarginTop: "16" },
	"& > * + *, & .sectionbody > * + *, & .content > * + *, & :is(.sect2, .sect3, .sect4, .sect5) > * + *": { mt: "3" },
	"& .sect1, & .sect2, & .sect3, & .sect4, & .sect5": { mt: "5" },
	"& :is(h2, h3, h4, h5, h6) + *": { mt: "3" },
	"& h5, & h6": { fontWeight: "semibold" },
	"& li > * + *, & dd > * + *": { mt: "2" },
	"& dt": { fontWeight: "semibold", mt: "3" },
	"& dd": { pl: "5", mt: "1" },
	"& ol.loweralpha": { listStyle: "lower-alpha" },
	"& ol.upperalpha": { listStyle: "upper-alpha" },
	"& ol.lowerroman": { listStyle: "lower-roman" },
	"& ol.upperroman": { listStyle: "upper-roman" },
	"& ul.checklist, & ul.none, & ul.no-bullet": { listStyle: "none", pl: "1" },
	// A block's title, above its content.
	"& .title, & caption": { fontSize: "sm", fontWeight: "medium", color: "fg.muted", textAlign: "left", mb: "1" },
	"& .title + *": { mt: "0" },
	"& #toc": { borderWidth: "1px", borderColor: "border.default", borderRadius: "md", px: "4", py: "3", w: "fit-content", maxW: "full" },
	"& #toctitle": { fontWeight: "semibold", mb: "1" },
	"& #toc ul": { listStyle: "none", pl: "0" },
	"& #toc ul ul": { pl: "4", mt: "1" },
	"& .admonitionblock": { borderLeftWidth: "3px", borderColor: "border.strong", bg: "bg.subtle", borderRadius: "sm", px: "4", py: "3" },
	"& .admonitionblock.tip": { borderColor: "success.solid" },
	"& .admonitionblock.note": { borderColor: "info.solid" },
	"& .admonitionblock:is(.warning, .important)": { borderColor: "warning.solid" },
	"& .admonitionblock.caution": { borderColor: "danger.solid" },
	"& .admonitionblock > table, & .admonitionblock > table > tbody, & .admonitionblock > table > tbody > tr": { display: "block" },
	"& .admonitionblock > table > tbody > tr > td": { display: "block", borderWidth: "0", p: "0" },
	"& .admonitionblock td.icon .title": { fontWeight: "semibold", color: "fg.default" },
	"& :is(.exampleblock, .sidebarblock) > .content": { borderWidth: "1px", borderColor: "border.default", borderRadius: "md", px: "4", py: "3" },
	"& .sidebarblock > .content": { bg: "bg.subtle" },
	"& .attribution": { color: "fg.muted", fontSize: "sm", mt: "1" },
	"& table.stretch": { w: "full" },
	"& :is(.colist, .hdlist, .qanda) > table :is(th, td)": { borderWidth: "0" },
	"& table.tableblock": { overflowWrap: "anywhere" },
	"& th.tableblock": { bg: "bg.subtle", fontWeight: "semibold" },
	"& .halign-left": { textAlign: "left" },
	"& .halign-center, & .text-center": { textAlign: "center" },
	"& .halign-right, & .text-right": { textAlign: "right" },
	"& .text-center img": { display: "inline-block" },
	"& .image img, & a > img": { display: "inline-block", verticalAlign: "middle" },
	"& #footnotes": { fontSize: "sm", color: "fg.muted" },
});
</script>

<template>
	<ProblemAlert v-if="html.error.value" :error="html.error.value" @retry="html.reload()" />
	<Skeleton v-else-if="html.data.value === undefined" :rows="4" />
	<!-- eslint-disable-next-line vue/no-v-html -- sanitised by DOMPurify in renderAsciidoc -->
	<div v-else ref="root" :class="cx(prose, document)" data-testid="asciidoc" @click="follow" v-html="html.data.value" />
</template>
