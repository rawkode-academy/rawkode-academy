<script setup lang="ts">
/** Sanitised Markdown, styled for reading. */
import { computed } from "vue";
import { css } from "styled-system/css";
import { renderMarkdown } from "../../lib/markdown.ts";
import { prose } from "../ui/prose.ts";

const props = defineProps<{ source: string; empty?: string }>();
const html = computed(() => renderMarkdown(props.source));

const muted = css({ color: "fg.subtle", fontStyle: "italic" });
</script>

<template>
	<!-- eslint-disable-next-line vue/no-v-html -- sanitised by DOMPurify in renderMarkdown -->
	<div v-if="props.source.trim()" :class="prose" v-html="html" />
	<p v-else :class="muted">{{ props.empty ?? "Nothing written yet." }}</p>
</template>
