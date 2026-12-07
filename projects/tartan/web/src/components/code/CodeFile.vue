<script setup lang="ts">
/**
 * One file's contents, highlighted by Pierre's `File`. Line numbers link to `#L<n>`; a
 * clicked number selects that line and tells the page, so the address can name it.
 */
import { File, type LineAnnotation } from "@pierre/diffs";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { css } from "styled-system/css";
import { token } from "styled-system/tokens";
import type { DiffNote } from "../../lib/code.ts";
import { PIERRE_CSS, pierreThemeType } from "../../lib/pierre-theme.ts";
import { settings } from "../../lib/settings.ts";

const props = defineProps<{
	name: string;
	contents: string;
	/** The selected line, if any. */
	line?: number | null;
	notes?: readonly DiffNote[];
}>();
const emit = defineEmits<{ line: [number] }>();

const host = ref<HTMLElement>();
let view: File<DiffNote> | undefined;

const annotations = (): LineAnnotation<DiffNote>[] =>
	(props.notes ?? []).map((note) => ({ lineNumber: note.line, metadata: note }));

const note = (annotation: LineAnnotation<DiffNote>) => {
	const el = document.createElement("div");
	el.className = "tartan-note";
	el.textContent = annotation.metadata?.text ?? "";
	el.style.cssText = `padding:4px 12px;font:12px/1.5 system-ui,sans-serif;border-left:3px solid ${token.var("colors.warning.solid")}`;
	return el;
};

const draw = () => {
	if (!host.value) return;
	view ??= new File<DiffNote>({
		themeType: pierreThemeType(),
		overflow: "scroll",
		disableFileHeader: true,
		unsafeCSS: PIERRE_CSS,
		enableLineSelection: true,
		renderAnnotation: note,
		onLineNumberClick: ({ lineNumber }) => emit("line", lineNumber),
	});
	view.render({
		file: { name: props.name, contents: props.contents },
		containerWrapper: host.value,
		lineAnnotations: annotations(),
	});
	if (props.line) view.setSelectedLines({ start: props.line, end: props.line });
};

onMounted(draw);
watch(() => [props.name, props.contents, props.notes], draw);
watch(() => props.line, (line) => view?.setSelectedLines(line ? { start: line, end: line } : null));
watch(() => settings.theme, () => view?.setThemeType(pierreThemeType()));
onBeforeUnmount(() => view?.cleanUp());

const styles = { root: css({ minW: 0, overflow: "hidden" }) };
</script>

<template>
	<div ref="host" :class="styles.root" data-testid="code-file" />
</template>
