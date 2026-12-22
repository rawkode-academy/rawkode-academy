<script setup lang="ts">
/** A document of the repository, rendered by the markup its name says: AsciiDoc or Markdown. */
import { computed, defineAsyncComponent } from "vue";
import MarkdownView from "../issues/MarkdownView.vue";
import Skeleton from "../ui/Skeleton.vue";
import { isAsciidoc } from "../../lib/code.ts";

const AsciidocView = defineAsyncComponent({
	loader: () => import("./AsciidocView.vue"),
	loadingComponent: Skeleton,
});

const props = defineProps<{
	org: string;
	repo: string;
	/** The commit shown, and the ref the page names it by. */
	at: { ref: string; sha: string };
	path: string;
	/** Its text, when the page has read it already. */
	source?: string;
}>();
const asciidoc = computed(() => isAsciidoc(props.path));
</script>

<template>
	<AsciidocView v-if="asciidoc" v-bind="props" />
	<MarkdownView v-else :source="props.source ?? ''" />
</template>
