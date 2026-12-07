<script setup lang="ts">
/**
 * A patch, file by file, through Pierre's `FileDiff`: split or stacked, highlighted, with an
 * extension's notes under the lines they name. Each file is a section with an anchor (its
 * path), so a file list can jump to it.
 */
import { FileDiff, type DiffLineAnnotation, type FileDiffMetadata } from "@pierre/diffs";
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { css } from "styled-system/css";
import { token } from "styled-system/tokens";
import { annotationsFor, type DiffNote } from "../../lib/code.ts";
import { PIERRE_CSS, pierreThemeType } from "../../lib/pierre-theme.ts";
import { settings } from "../../lib/settings.ts";

const props = defineProps<{
	files: readonly FileDiffMetadata[];
	diffStyle?: "split" | "unified";
	notes?: readonly DiffNote[];
}>();

const hosts = ref<HTMLElement[]>([]);
let views: FileDiff<DiffNote>[] = [];

// Pierre draws in a shadow root, which inherits the page's custom properties.
const toneColour: Record<string, string> = {
	danger: token.var("colors.danger.solid"),
	warning: token.var("colors.warning.solid"),
	success: token.var("colors.success.solid"),
	info: token.var("colors.info.solid"),
	accent: token.var("colors.accent.solid"),
};

const note = (annotation: DiffLineAnnotation<DiffNote>) => {
	const el = document.createElement("div");
	const tone = annotation.metadata?.tone ?? "warning";
	el.textContent = annotation.metadata?.text ?? "";
	el.style.cssText =
		`padding:4px 12px;font:12px/1.5 system-ui,sans-serif;border-left:3px solid ${toneColour[tone] ?? token.var("colors.border.strong")}`;
	return el;
};

const cleanUp = () => {
	for (const view of views) view.cleanUp();
	views = [];
};

const draw = async () => {
	cleanUp();
	await nextTick();
	props.files.forEach((fileDiff, index) => {
		const host = hosts.value[index];
		if (!host) return;
		const view = new FileDiff<DiffNote>({
			themeType: pierreThemeType(),
			diffStyle: props.diffStyle ?? "split",
			overflow: "scroll",
			unsafeCSS: PIERRE_CSS,
			stickyHeader: true,
			renderAnnotation: note,
		});
		view.render({
			fileDiff,
			containerWrapper: host,
			lineAnnotations: annotationsFor(fileDiff.name, props.notes ?? []),
		});
		views.push(view);
	});
};

onMounted(draw);
watch(() => [props.files, props.notes], draw);
watch(() => props.diffStyle, () => {
	for (const view of views) view.setOptions({ ...view.options, diffStyle: props.diffStyle ?? "split" });
	for (const view of views) view.rerender();
});
watch(() => settings.theme, () => views.forEach((view) => view.setThemeType(pierreThemeType())));
onBeforeUnmount(cleanUp);

const styles = {
	list: css({ display: "grid", gap: "4" }),
	file: css({
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		bg: "bg.surface",
		overflow: "hidden",
		scrollMarginTop: "4",
	}),
};
</script>

<template>
	<div :class="styles.list">
		<section
			v-for="(file, index) in props.files"
			:id="`diff-${file.name}`"
			:key="`${file.prevName ?? ''}:${file.name}:${index}`"
			:class="styles.file"
			:aria-label="file.name"
			data-testid="diff-file"
		>
			<div :ref="(el) => { if (el) hosts[index] = el as HTMLElement }" />
		</section>
	</div>
</template>
