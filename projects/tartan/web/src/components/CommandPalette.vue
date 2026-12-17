<script setup lang="ts">
/**
 * The command palette, over every page. Ctrl/Cmd-K searches the forge: groups and repositories,
 * the forge's pages, the current repository's pages and tabs, and its files at the default
 * branch. Typing `>` first (or opening it with Ctrl/Cmd-Shift-K) searches commands: the current
 * repository's extension commands and the forge's own (theme, palette, sidebar, sign out).
 * Arrow keys move, Enter opens, Escape closes; deleting the `>` goes back to searching.
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from "vue";
import { DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle, VisuallyHidden } from "reka-ui";
import { useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { dialog } from "styled-system/recipes";
import { client, registry, signOut } from "../lib/client.ts";
import { closePalette, COMMAND_PREFIX, modeOf, openPalette, palette, paletteShortcut, rank, termOf, type PaletteItem } from "../lib/command-palette.ts";
import { basePath, commands, pagePath, tabs } from "../lib/contributions.ts";
import { iconFor } from "../lib/icons.ts";
import { toggleSidebar } from "../lib/layout.ts";
import { PALETTES } from "../lib/palettes.ts";
import { joinPath, nodeLocation, orgParam, projectLocation, repoLocation, repoParams, splitPath } from "../lib/paths.ts";
import { projectTitle } from "../lib/projects.ts";
import { settings } from "../lib/settings.ts";
import type { ProjectInfo } from "../lib/types.ts";
import { runAction } from "../lib/ui-actions.ts";
import Kbd from "./ds/Kbd.vue";
import Spinner from "./ds/Spinner.vue";
import Icon from "./ui/Icon.vue";

const route = useRoute();
const router = useRouter();
const id = useId();
const listId = `${id}-list`;
const optionId = (index: number) => `${id}-option-${index}`;

// ---------------------------------------------------------------------------------------------
// What there is to find

const nodes = ref<{ kind: "group" | "repo"; path: string }[]>([]);
const loadNodes = async () => {
	try {
		nodes.value = await client.allNodes();
	} catch {
		// The palette still offers pages and commands.
	}
};

/** The repository the page is about, by its path: a repository page, or its overview. */
const repoPath = computed((): string | null => {
	if (typeof route.params.repo === "string") return joinPath(orgParam(route.params), route.params.repo);
	if (route.name === "node") {
		const path = ([] as string[]).concat(route.params.path ?? []).join("/");
		return nodes.value.some((n) => n.kind === "repo" && n.path === path) ? path : null;
	}
	return null;
});
const here = computed(() => (repoPath.value ? splitPath(repoPath.value) : null));

/** The default branch's files of each repository the palette has listed, by repository path. */
const files = ref(new Map<string, { ref: string; paths: string[] } | "loading" | "none">());
const loadFiles = async (org: string, repo: string) => {
	const key = joinPath(org, repo);
	if (files.value.has(key)) return;
	files.value.set(key, "loading");
	try {
		const head = (await client.code.refs(org, repo)).head;
		if (!head) return void files.value.set(key, "none");
		const found = await client.code.search(org, repo, head.sha, "");
		files.value.set(key, { ref: head.name, paths: found.paths });
	} catch {
		files.value.set(key, "none");
	}
};

/** The monorepo projects of each repository the palette has listed, by repository path. */
const projects = ref(new Map<string, ProjectInfo[] | "loading" | "none">());
const loadProjects = async (org: string, repo: string) => {
	const key = joinPath(org, repo);
	if (projects.value.has(key)) return;
	projects.value.set(key, "loading");
	try {
		projects.value.set(key, await client.listProjects(org, repo));
	} catch {
		projects.value.set(key, "none");
	}
};

watch(
	() => settings.sandbox,
	() => {
		files.value.clear();
		projects.value.clear();
	},
);

watch(
	[() => palette.open, here],
	([open, at]) => {
		if (!open) return;
		void loadNodes();
		if (at) {
			void registry.ensure(at.org, at.repo);
			void loadFiles(at.org, at.repo);
			void loadProjects(at.org, at.repo);
		}
	},
);

// ---------------------------------------------------------------------------------------------
// The rows

const go = (to: Parameters<typeof router.push>[0]) => () => router.push(to);

const searchItems = computed((): PaletteItem[] => {
	const items: PaletteItem[] = [];
	const term = termOf(palette.query);
	const at = here.value;
	if (at) {
		const section = at.repo;
		const params = repoParams(at.org, at.repo);
		items.push(
			{ id: "repo:overview", section, title: "Overview", detail: repoPath.value!, icon: "repo", run: go(repoLocation(at.org, at.repo)) },
			{ id: "repo:code", section, title: "Code", detail: "Files", icon: "code", keywords: "tree browse files", run: go({ name: "code-tree", params: { ...params, rest: [] } }) },
			{ id: "repo:changes", section, title: "Changes", detail: "History", icon: "history", keywords: "commits log history", run: go({ name: "changes", params }) },
			{ id: "repo:activity", section, title: "Activity", icon: "inbox", keywords: "events feed", run: go({ name: "activity", params }) },
		);
		const all = registry.get(at.org, at.repo);
		for (const tab of tabs(all)) {
			items.push({
				id: `repo:tab:${tab.extension}/${tab.id}`,
				section,
				title: tab.title ?? tab.extensionName,
				detail: tab.title && tab.title !== tab.extensionName ? tab.extensionName : undefined,
				icon: iconFor(tab.icon),
				run: go(pagePath(basePath(all, at.org, at.repo, tab.extension), tab)),
			});
		}
		if (!term) {
			items.push({
				id: "repo:search",
				section,
				title: "Search the code",
				icon: "search",
				keywords: "grep find text",
				run: go({ name: "code-search", params }),
			});
		}
		const repoProjects = repoPath.value ? projects.value.get(repoPath.value) : undefined;
		if (Array.isArray(repoProjects) && repoProjects.length >= 2) {
			items.push(
				...repoProjects.map((p): PaletteItem => ({
					id: `project:${p.name}`,
					section: `Projects in ${at.repo}`,
					title: projectTitle(p),
					detail: p.group ? `${p.group} · ${p.root || "/"}` : (p.root || "/"),
					icon: "folder",
					keywords: [p.name, p.group ?? "", p.root].filter(Boolean).join(" "),
					run: go(projectLocation(at.org, at.repo, p.name)),
				})),
			);
		}
	}
	items.push(
		...nodes.value.map((node): PaletteItem => ({
			id: `node:${node.path}`,
			section: "Groups and repositories",
			title: node.path,
			icon: node.kind === "repo" ? "repo" : "org",
			run: go(nodeLocation(node.path)),
		})),
	);
	const listed = repoPath.value ? files.value.get(repoPath.value) : undefined;
	if (at && term && listed && typeof listed === "object") {
		items.push(
			...listed.paths.map((path): PaletteItem => ({
				id: `file:${path}`,
				section: `Files in ${at.repo}`,
				title: path.split("/").pop() ?? path,
				detail: path,
				icon: "file",
				run: go({ name: "code-blob", params: { ...repoParams(at.org, at.repo), rest: [listed.ref, ...path.split("/")] } }),
			})),
		);
	}
	items.push(
		{ id: "page:home", section: "Pages", title: "Home", detail: "Every group", icon: "org", keywords: "orgs groups", run: go({ name: "orgs" }) },
		{ id: "page:inbox", section: "Pages", title: "Inbox", detail: "Notifications", icon: "inbox", keywords: "notifications", run: go({ name: "inbox" }) },
		{ id: "page:settings", section: "Pages", title: "Settings", icon: "settings", keywords: "preferences tokens sessions account", run: go({ name: "settings" }) },
		{ id: "page:design", section: "Pages", title: "Design system", icon: "puzzle", keywords: "components sett", run: go({ name: "design" }) },
	);
	if (at && term) {
		items.push({
			id: "repo:search",
			section: `Search in ${at.repo}`,
			// Offered for whatever is typed as a fallback after matching projects, nodes and files.
			title: `Search the code for “${term}”`,
			icon: "search",
			keywords: term,
			run: go({ name: "code-search", params: repoParams(at.org, at.repo), query: { q: term } }),
		});
	}
	return items;
});

const commandItems = computed((): PaletteItem[] => {
	const items: PaletteItem[] = [];
	const at = here.value;
	if (at) {
		const all = registry.get(at.org, at.repo);
		for (const command of commands(all)) {
			items.push({
				id: `command:${command.extension}/${command.id}`,
				section: at.repo,
				title: command.title,
				detail: command.extensionName,
				icon: iconFor(command.icon),
				run: async () => {
					try {
						await runAction(
							(extension, action, body) => client.act(at.org, at.repo, extension, action, body),
							command.extension,
							{ id: command.action },
							{ payload: {} },
							{ router, base: basePath(all, at.org, at.repo, command.extension) },
						);
						void registry.refresh(at.org, at.repo);
					} catch {
						// Shown as a toast.
					}
				},
			});
		}
	}
	const section = "Tartan";
	items.push(
		{ id: "cmd:sidebar", section, title: "Toggle the sidebar", icon: "sidebar", keywords: "tree navigation hide show", run: toggleSidebar },
		{ id: "cmd:theme:light", section, title: "Theme: Light", icon: "sun", keywords: "appearance mode", run: () => (settings.theme = "light") },
		{ id: "cmd:theme:dark", section, title: "Theme: Dark", icon: "moon", keywords: "appearance mode", run: () => (settings.theme = "dark") },
		{ id: "cmd:theme:system", section, title: "Theme: Match the system", icon: "monitor", keywords: "appearance mode auto", run: () => (settings.theme = "system") },
		...PALETTES.map((p): PaletteItem => ({
			id: `cmd:palette:${p.id}`,
			section,
			title: `Colours: ${p.name}`,
			detail: settings.palette === p.id ? "Current" : undefined,
			icon: "sun",
			keywords: "palette colours colors scheme",
			run: () => (settings.palette = p.id),
		})),
		{ id: "cmd:inbox", section, title: "Open the inbox", icon: "inbox", keywords: "notifications", run: go({ name: "inbox" }) },
		{ id: "cmd:settings", section, title: "Open settings", icon: "settings", keywords: "preferences", run: go({ name: "settings" }) },
		{
			id: "cmd:sign-out",
			section,
			title: "Sign out",
			icon: "logout",
			keywords: "log out leave",
			run: async () => {
				await signOut();
				await router.push({ name: "sign-in" });
			},
		},
	);
	return items;
});

const mode = computed(() => modeOf(palette.query));
const results = computed(() => {
	const term = termOf(palette.query);
	return rank(term, mode.value === "commands" ? commandItems.value : searchItems.value, term ? 8 : 6);
});
const sections = computed(() => {
	const out: { name: string; rows: { item: PaletteItem; index: number }[] }[] = [];
	results.value.forEach((item, index) => {
		const last = out[out.length - 1];
		if (last?.name === item.section) last.rows.push({ item, index });
		else out.push({ name: item.section, rows: [{ item, index }] });
	});
	return out;
});
const loadingFiles = computed(
	() => mode.value === "search" && !!termOf(palette.query) && !!repoPath.value && files.value.get(repoPath.value) === "loading",
);

// ---------------------------------------------------------------------------------------------
// Keys

const active = ref(0);
watch(() => palette.query, () => (active.value = 0));
const list = ref<HTMLElement>();
watch(active, async (index) => {
	await nextTick();
	list.value?.querySelector(`#${CSS.escape(optionId(index))}`)?.scrollIntoView({ block: "nearest" });
});

const choose = (item: PaletteItem | undefined) => {
	if (!item) return;
	closePalette();
	void item.run();
};

const onInputKey = (event: KeyboardEvent) => {
	const count = results.value.length;
	if (event.key === "ArrowDown" || event.key === "ArrowUp") {
		event.preventDefault();
		if (count) active.value = (active.value + (event.key === "ArrowDown" ? 1 : -1) + count) % count;
	} else if (event.key === "Home" && event.ctrlKey) {
		active.value = 0;
	} else if (event.key === "Enter" && !event.isComposing) {
		event.preventDefault();
		choose(results.value[active.value]);
	}
};

/** Ctrl/Cmd-K anywhere opens (or closes) the palette; with Shift, in command mode. */
const onGlobalKey = (event: KeyboardEvent) => {
	const wanted = paletteShortcut(event);
	if (!wanted) return;
	event.preventDefault();
	if (palette.open && modeOf(palette.query) === wanted) closePalette();
	else if (palette.open) palette.query = wanted === "commands" ? `${COMMAND_PREFIX}${palette.query}` : termOf(palette.query);
	else openPalette(wanted);
};
onMounted(() => document.addEventListener("keydown", onGlobalKey));
onBeforeUnmount(() => {
	document.removeEventListener("keydown", onGlobalKey);
	closePalette();
});

const input = ref<HTMLInputElement>();
const focusInput = (event: Event) => {
	event.preventDefault();
	input.value?.focus();
	// The caret after the `>`, ready to type a command.
	const end = input.value?.value.length ?? 0;
	input.value?.setSelectionRange(end, end);
};

const open = computed({ get: () => palette.open, set: (value) => (palette.open = value) });

const recipe = dialog({ size: "lg", placement: "top" });
const styles = {
	content: css({ overflow: "hidden", p: "0" }),
	search: css({
		display: "flex",
		alignItems: "center",
		gap: "2.5",
		px: "4",
		borderBottomWidth: "1px",
		borderColor: "border.default",
		color: "fg.subtle",
	}),
	mode: css({
		fontFamily: "mono",
		fontSize: "sm",
		px: "1.5",
		py: "0.5",
		borderRadius: "sm",
		bg: "accent.subtle",
		color: "accent.fg",
		whiteSpace: "nowrap",
	}),
	input: css({
		flex: 1,
		minW: 0,
		h: "14",
		bg: "transparent",
		color: "fg.default",
		fontSize: "lg",
		outline: "none",
		_placeholder: { color: "fg.subtle" },
	}),
	list: css({ overflowY: "auto", maxH: "min(28rem, calc(100dvh - 12rem))", p: "1.5", scrollPaddingBlock: "8" }),
	heading: css({
		px: "2.5",
		pt: "2.5",
		pb: "1",
		fontSize: "xs",
		fontWeight: "semibold",
		color: "fg.subtle",
		textTransform: "uppercase",
		letterSpacing: "0.06em",
	}),
	option: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, auto) minmax(0, 1fr)",
		alignItems: "center",
		columnGap: "2.5",
		px: "2.5",
		py: "2",
		borderRadius: "md",
		cursor: "pointer",
		color: "fg.default",
		"&[aria-selected=true]": { bg: "accent.subtle", color: "accent.fg" },
	}),
	icon: css({ color: "fg.subtle", "[aria-selected=true] &": { color: "accent.fg" } }),
	title: css({ fontSize: "md", fontWeight: "medium", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }),
	detail: css({
		fontSize: "sm",
		color: "fg.subtle",
		whiteSpace: "nowrap",
		overflow: "hidden",
		textOverflow: "ellipsis",
		direction: "rtl",
		textAlign: "left",
	}),
	empty: css({ display: "flex", alignItems: "center", justifyContent: "center", gap: "2", py: "10", color: "fg.muted", fontSize: "md" }),
	footer: css({
		display: { base: "none", sm: "flex" },
		flexWrap: "wrap",
		alignItems: "center",
		gap: "4",
		px: "4",
		py: "2",
		borderTopWidth: "1px",
		borderColor: "border.default",
		bg: "bg.subtle",
		fontSize: "sm",
		color: "fg.muted",
	}),
	hint: css({ display: "inline-flex", alignItems: "center", gap: "1.5" }),
	spacer: css({ flex: 1 }),
};
</script>

<template>
	<DialogRoot v-model:open="open">
		<DialogPortal>
			<DialogOverlay :class="recipe.overlay" />
			<div :class="recipe.positioner">
				<DialogContent :class="[recipe.content, styles.content]" data-testid="command-palette" @open-auto-focus="focusInput">
					<VisuallyHidden>
						<DialogTitle>Command palette</DialogTitle>
						<DialogDescription>
							Search groups, repositories, pages and files. Type {{ COMMAND_PREFIX }} for commands.
						</DialogDescription>
					</VisuallyHidden>
					<div :class="styles.search">
						<span v-if="mode === 'commands'" :class="styles.mode" data-testid="palette-mode">Commands</span>
						<Icon v-else name="search" :size="18" />
						<input
							ref="input"
							v-model="palette.query"
							:class="styles.input"
							type="text"
							role="combobox"
							aria-autocomplete="list"
							aria-expanded="true"
							:aria-controls="listId"
							:aria-activedescendant="results.length ? optionId(active) : undefined"
							:aria-label="mode === 'commands' ? 'Run a command' : 'Search or jump to'"
							:placeholder="mode === 'commands' ? 'Run a command…' : 'Search or jump to… (type > for commands)'"
							autocomplete="off"
							spellcheck="false"
							data-testid="palette-input"
							@keydown="onInputKey"
						/>
						<Spinner v-if="loadingFiles" size="sm" label="Listing files" />
					</div>
					<div :id="listId" ref="list" :class="styles.list" role="listbox" :aria-label="mode === 'commands' ? 'Commands' : 'Results'">
						<div v-for="section in sections" :key="section.name" role="group" :aria-labelledby="`${listId}-${section.name}`">
							<div :id="`${listId}-${section.name}`" :class="styles.heading" role="presentation">{{ section.name }}</div>
							<div
								v-for="row in section.rows"
								:id="optionId(row.index)"
								:key="row.item.id"
								role="option"
								:aria-selected="row.index === active"
								:class="styles.option"
								:data-item="row.item.id"
								@mousemove="active = row.index"
								@mousedown.prevent
								@click="choose(row.item)"
							>
								<Icon :name="row.item.icon" :size="16" :class="styles.icon" />
								<span :class="styles.title">{{ row.item.title }}</span>
								<span v-if="row.item.detail" :class="styles.detail"><bdi>{{ row.item.detail }}</bdi></span>
							</div>
						</div>
						<p v-if="results.length === 0" :class="styles.empty" role="status">
							{{ mode === "commands" ? "No commands match." : "Nothing matches." }}
						</p>
					</div>
					<div :class="styles.footer" aria-hidden="true">
						<span :class="styles.hint"><Kbd :keys="['ArrowUp']" /><Kbd :keys="['ArrowDown']" /> to move</span>
						<span :class="styles.hint"><Kbd :keys="['Enter']" /> to open</span>
						<span :class="styles.hint"><Kbd :keys="['Escape']" /> to close</span>
						<span :class="styles.spacer" />
						<span v-if="mode === 'search'" :class="styles.hint"><Kbd :keys="['>']" /> commands <Kbd :keys="['Mod', 'Shift', 'K']" /></span>
						<span v-else :class="styles.hint">Delete <Kbd :keys="['>']" /> to search <Kbd :keys="['Mod', 'K']" /></span>
					</div>
				</DialogContent>
			</div>
		</DialogPortal>
	</DialogRoot>
</template>
