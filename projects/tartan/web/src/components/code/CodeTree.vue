<script setup lang="ts">
/**
 * A repository's files in Pierre's file tree. Directories load as they open: `load` lists one
 * and its entries join the tree. With `status`, rows show a change's added, modified, deleted
 * and renamed files. Choosing a row emits its path (directories end in `/`).
 */
import { FileTree, type GitStatusEntry } from "@pierre/trees";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { css } from "styled-system/css";
import { PIERRE_CSS } from "../../lib/pierre-theme.ts";

const props = defineProps<{
	/** The paths known so far; directories end in `/`. */
	paths: readonly string[];
	/** The open row's path, selected and scrolled to. */
	selected?: string | null;
	/** Directories to open at first. */
	expanded?: readonly string[];
	status?: readonly GitStatusEntry[];
	/** Lists a directory (`src/`), answering its entries' paths. */
	load?: (dir: string) => Promise<string[]>;
	label?: string;
}>();
const emit = defineEmits<{ select: [string] }>();

const host = ref<HTMLElement>();
let tree: FileTree | undefined;
const known = new Set<string>();
const loaded = new Set<string>();
let unsubscribe: (() => void) | undefined;
let quiet = false;

const addPaths = (paths: readonly string[]) => {
	const fresh = paths.filter((path) => !known.has(path));
	if (fresh.length === 0 || !tree) return;
	for (const path of fresh) known.add(path);
	tree.batch(fresh.map((path) => ({ type: "add" as const, path })));
};

/** Loads every open directory not listed yet. */
const loadOpen = () => {
	if (!tree || !props.load) return;
	for (const path of [...known]) {
		if (!path.endsWith("/") || loaded.has(path)) continue;
		const item = tree.getItem(path);
		if (!item || !("isExpanded" in item) || !item.isExpanded()) continue;
		loaded.add(path);
		void props.load(path).then(addPaths, () => loaded.delete(path));
	}
};

const select = (path: string | null | undefined) => {
	if (!tree || !path) return;
	const item = tree.getItem(path);
	if (!item) return;
	quiet = true;
	for (const other of tree.getSelectedPaths()) if (other !== path) tree.getItem(other)?.deselect();
	if (!item.isSelected()) item.select();
	quiet = false;
	tree.scrollToPath(path, { focus: false, offset: "nearest" });
};

onMounted(() => {
	if (!host.value) return;
	for (const path of props.paths) known.add(path);
	// The directories the page opened with are listed already.
	for (const dir of props.expanded ?? []) loaded.add(dir);
	tree = new FileTree({
		paths: [...props.paths],
		initialExpandedPaths: [...(props.expanded ?? [])],
		initialSelectedPaths: props.selected ? [props.selected] : [],
		gitStatus: props.status ? [...props.status] : undefined,
		search: true,
		density: "compact",
		unsafeCSS: PIERRE_CSS,
		onSelectionChange: (paths) => {
			if (quiet) return;
			const path = paths[0];
			if (path) emit("select", path);
		},
	});
	tree.render({ containerWrapper: host.value });
	unsubscribe = tree.subscribe(loadOpen);
	if (props.selected) select(props.selected);
});

watch(() => props.paths, addPaths);
watch(() => props.selected, select);
watch(() => props.status, (status) => tree?.setGitStatus(status ? [...status] : undefined));
onBeforeUnmount(() => {
	unsubscribe?.();
	tree?.cleanUp();
});

const styles = {
	root: css({
		h: "full",
		minH: "60",
		// Pierre's tree on the page's tokens, so it follows the theme setting.
		"--trees-bg-override": "token(colors.bg.surface)",
		"--trees-bg-muted-override": "token(colors.bg.subtle)",
		"--trees-fg-override": "token(colors.fg.default)",
		"--trees-fg-muted-override": "token(colors.fg.muted)",
		"--trees-accent-override": "token(colors.accent.solid)",
		"--trees-selected-bg-override": "token(colors.accent.subtle)",
		"--trees-border-color-override": "token(colors.border.default)",
	}),
};
</script>

<template>
	<div ref="host" :class="styles.root" :aria-label="props.label ?? 'Files'" data-testid="code-tree" />
</template>
