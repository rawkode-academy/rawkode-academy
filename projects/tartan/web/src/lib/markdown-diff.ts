/**
 * Two versions of a Markdown text as one, with the words that differ marked. Blocks (paragraphs,
 * list items, tables, code) are matched first, so a paragraph moved or rewritten is shown whole
 * and a small edit is shown as the few words it is.
 */

import { diffArrays } from "diff";
import { lexer, Marked, type Token, type Tokens } from "marked";
import { openOutside, sanitizedTemplate } from "./html.ts";

export interface Words {
	kind: "same" | "added" | "removed";
	text: string;
}

/** Inline code, links and bold text stay whole, so that marking a word never breaks one. */
const WORD = /`+[^`]*`+[^\s`]*|!?\[[^\]]*\]\([^)]*\)[^\s]*|\*\*[^*]+\*\*[^\s]*|\S+/g;

const wordsOf = (text: string): string[] => text.match(WORD) ?? [];

/** The words of `after`, with those that `before` had in their place. */
export const diffWords = (before: string, after: string): Words[] =>
	diffArrays(wordsOf(before), wordsOf(after)).map((part) => ({
		kind: part.added ? "added" : part.removed ? "removed" : "same",
		text: part.value.join(" "),
	}));

/** Below this share of common words, two texts are shown one after the other. */
const ALIKE = 0.4;

const alike = (words: Words[]): boolean => {
	const count = (kind: Words["kind"]) => words.filter((w) => w.kind === kind).reduce((n, w) => n + wordsOf(w.text).length, 0);
	const kept = count("same");
	return kept / Math.max(1, kept + Math.max(count("added"), count("removed"))) >= ALIKE;
};

const marked = new Marked({ gfm: true, breaks: false });
const blockHtml = (source: string) => marked.parse(source, { async: false });
const inlineHtml = (source: string) => marked.parseInline(source, { async: false });

const wordsHtml = (words: Words[]): string =>
	words
		.map(({ kind, text }) => {
			const html = inlineHtml(text);
			return kind === "added" ? `<ins>${html}</ins>` : kind === "removed" ? `<del>${html}</del>` : html;
		})
		.join(" ");

const norm = (text: string) => text.replace(/\s+/g, " ").trim();
const blocksOf = (source: string): Token[] => lexer(source).filter((token) => token.type !== "space");

const whole = (kind: "added" | "removed", html: string) => `<div class="diff-${kind}">${html}</div>`;

/** Pairs up what two lists have in common, and calls back for each stretch that differs. */
const align = <T>(before: T[], after: T[], key: (item: T) => string, same: (item: T) => string, changed: (gone: T[], came: T[]) => string) => {
	let html = "";
	let gone: T[] = [];
	let came: T[] = [];
	const flush = () => {
		if (gone.length || came.length) html += changed(gone, came);
		gone = [];
		came = [];
	};
	for (const part of diffArrays(before, after, { comparator: (a, b) => key(a) === key(b) })) {
		if (part.removed) gone.push(...part.value);
		else if (part.added) came.push(...part.value);
		else {
			flush();
			html += part.value.map(same).join("");
		}
	}
	flush();
	return html;
};

/** A changed stretch, item by item: pairs that read alike as marked words, the rest whole. */
const inPairs = <T>(gone: T[], came: T[], pair: (old: T, now: T) => string | null, one: (item: T, kind: "added" | "removed") => string) => {
	let html = "";
	let next = 0;
	for (const old of gone) {
		let found: string | null = null;
		for (let i = next; i < came.length && found === null; i++) {
			found = pair(old, came[i]!);
			if (found === null) continue;
			html += came.slice(next, i).map((item) => one(item, "added")).join("");
			next = i + 1;
		}
		html += found ?? one(old, "removed");
	}
	return html + came.slice(next).map((item) => one(item, "added")).join("");
};

const listHtml = (before: Tokens.List, after: Tokens.List): string => {
	const item = (body: string, kind?: "added" | "removed" | "changed") => `<li${kind ? ` class="diff-${kind}"` : ""}>${body}</li>`;
	const check = (i: Tokens.ListItem) => (i.task ? `<input type="checkbox"${i.checked ? " checked" : ""}> ` : "");
	const plain = (i: Tokens.ListItem) => check(i) + blockHtml(i.text);
	const items = align(
		before.items,
		after.items,
		(i) => norm(i.raw.replace(/^\s*(?:[-*+]|\d+[.)])\s+/, "")),
		(i) => item(plain(i)),
		(gone, came) =>
			inPairs(
				gone,
				came,
				(old, now) => {
					const words = diffWords(old.text, now.text);
					// An item that holds more than a line of text is shown whole.
					const simple = [old, now].every((i) => !/\n\s*\n|\n\s*(?:[-*+]|\d+[.)]|```|\|)/.test(i.text));
					return simple && alike(words) ? item(check(now) + wordsHtml(words), old.checked === now.checked ? undefined : "changed") : null;
				},
				(i, kind) => item(plain(i), kind),
			),
	);
	const tag = after.ordered ? "ol" : "ul";
	return `<${tag}>${items}</${tag}>`;
};

/** Two blocks of one kind as one, or null when they are better shown one after the other. */
const pairHtml = (old: Token, now: Token): string | null => {
	if (old.type !== now.type) return null;
	if (old.type === "list") return (old as Tokens.List).ordered === (now as Tokens.List).ordered ? listHtml(old as Tokens.List, now as Tokens.List) : null;
	if (old.type !== "paragraph" && old.type !== "heading") return null;
	const words = diffWords((old as Tokens.Paragraph).text, (now as Tokens.Paragraph).text);
	if (!alike(words)) return null;
	const tag = now.type === "heading" ? `h${(now as Tokens.Heading).depth}` : "p";
	return `<${tag}>${wordsHtml(words)}</${tag}>`;
};

/**
 * `after` as sanitised HTML, with what differs from `before` marked: `ins`, `del`, and the
 * classes `diff-added`, `diff-removed` and, for a task ticked or unticked, `diff-changed`.
 */
export const renderMarkdownDiff = (before: string, after: string): string => {
	const html = align(
		blocksOf(before),
		blocksOf(after),
		(block) => norm(block.raw),
		(block) => blockHtml(block.raw),
		(gone, came) => inPairs(gone, came, pairHtml, (block, kind) => whole(kind, blockHtml(block.raw))),
	);
	const template = sanitizedTemplate(html);
	for (const link of template.content.querySelectorAll("a[href]")) openOutside(link);
	return template.innerHTML;
};
