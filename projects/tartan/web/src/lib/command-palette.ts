/**
 * The command palette's state and matching. One palette serves the whole forge: Ctrl/Cmd-K
 * opens it to search groups, repositories, pages and the current repository's files; a query
 * starting with `>` searches commands instead, and Ctrl/Cmd-Shift-K opens it with that `>`
 * already typed. Deleting the `>` goes back to searching.
 */

import { reactive } from "vue";
import type { IconName } from "../components/ui/Icon.vue";

export type PaletteMode = "search" | "commands";

/** What starts command mode, as in VS Code. */
export const COMMAND_PREFIX = ">";

export const palette = reactive({ open: false, query: "" });

/** Opens the palette in `mode`, replacing whatever was typed before. */
export const openPalette = (mode: PaletteMode = "search"): void => {
	palette.query = mode === "commands" ? COMMAND_PREFIX : "";
	palette.open = true;
};

export const closePalette = (): void => {
	palette.open = false;
};

export const modeOf = (query: string): PaletteMode => (query.startsWith(COMMAND_PREFIX) ? "commands" : "search");

/** The words to match, without the mode's prefix. */
export const termOf = (query: string): string =>
	(modeOf(query) === "commands" ? query.slice(COMMAND_PREFIX.length) : query).trim();

/**
 * The palette a key press asks for: Ctrl/Cmd-K for search, with Shift for commands. A press
 * something else already handled (the Markdown editor's Mod-K link) is left alone.
 */
export const paletteShortcut = (event: KeyboardEvent): PaletteMode | null => {
	if (event.defaultPrevented || event.altKey || !(event.metaKey || event.ctrlKey)) return null;
	if (event.key.toLowerCase() !== "k" && event.code !== "KeyK") return null;
	return event.shiftKey ? "commands" : "search";
};

/** One row of the palette. */
export interface PaletteItem {
	id: string;
	/** The heading it is listed under. */
	section: string;
	title: string;
	/** A path or where it comes from, shown after the title and matched too. */
	detail?: string;
	icon: IconName;
	/** Extra words it answers to. */
	keywords?: string;
	run: () => unknown;
}

const isBoundary = (text: string, i: number) => i === 0 || /[\s/._:-]/.test(text[i - 1]!);

/**
 * How well `term` matches `text`, higher is better, or null when it does not: every character
 * of the term must appear in order. Matches at the start, at word starts and in runs score more,
 * and a shorter text breaks ties.
 */
export const score = (term: string, text: string): number | null => {
	const t = term.toLowerCase();
	const s = text.toLowerCase();
	if (!t) return 0;
	const at = s.indexOf(t);
	if (at !== -1) return 1000 - at * 2 + (isBoundary(s, at) ? 200 : 0) - s.length / 100;
	let points = 0;
	let from = 0;
	let previous = -2;
	for (const ch of t) {
		if (ch === " ") continue;
		const i = s.indexOf(ch, from);
		if (i === -1) return null;
		points += i === previous + 1 ? 8 : isBoundary(s, i) ? 6 : 1;
		previous = i;
		from = i + 1;
	}
	return points - s.length / 100;
};

/** The best score of an item across its title, detail and keywords. */
const itemScore = (term: string, item: PaletteItem): number | null => {
	const title = score(term, item.title);
	const others = [item.detail, item.keywords]
		.map((text) => (text === undefined ? null : score(term, text)))
		.filter((s): s is number => s !== null);
	// A hit in the title outranks the same hit in a path or keyword.
	const all = [...(title === null ? [] : [title + 50]), ...others];
	return all.length === 0 ? null : Math.max(...all);
};

/**
 * The items `term` matches, best first and at most `limit` from each section, keeping the
 * sections in the order they first appear. An empty term keeps every item in its order.
 */
export const rank = (term: string, items: readonly PaletteItem[], limit = 8): PaletteItem[] => {
	const sections: string[] = [];
	const bySection = new Map<string, { item: PaletteItem; score: number; index: number }[]>();
	items.forEach((item, index) => {
		const s = term ? itemScore(term, item) : 0;
		if (s === null) return;
		if (!bySection.has(item.section)) {
			sections.push(item.section);
			bySection.set(item.section, []);
		}
		bySection.get(item.section)!.push({ item, score: s, index });
	});
	return sections.flatMap((section) =>
		bySection
			.get(section)!
			.sort((a, b) => b.score - a.score || a.index - b.index)
			.slice(0, limit)
			.map(({ item }) => item),
	);
};
