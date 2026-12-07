/**
 * Markdown formatting for the editor's toolbar and shortcuts, as pure edits on text and a
 * selection, so they can be tested without a DOM. Each returns the new text and selection.
 */

export interface TextState {
	text: string;
	start: number;
	end: number;
}

export type Format = "bold" | "italic" | "strike" | "code" | "link" | "heading" | "quote" | "bullet" | "ordered" | "task";

const WRAP: Partial<Record<Format, [string, string, string]>> = {
	bold: ["**", "**", "bold text"],
	italic: ["_", "_", "italic text"],
	strike: ["~~", "~~", "struck text"],
	code: ["`", "`", "code"],
};

/** Wraps the selection in markers, or unwraps it when it is already wrapped. */
const wrap = (s: TextState, before: string, after: string, placeholder: string): TextState => {
	const selected = s.text.slice(s.start, s.end);
	const outer = s.text.slice(s.start - before.length, s.end + after.length);
	if (s.start >= before.length && outer === before + selected + after) {
		const text = s.text.slice(0, s.start - before.length) + selected + s.text.slice(s.end + after.length);
		return { text, start: s.start - before.length, end: s.end - before.length };
	}
	if (selected.startsWith(before) && selected.endsWith(after) && selected.length >= before.length + after.length) {
		const inner = selected.slice(before.length, selected.length - after.length);
		return { text: s.text.slice(0, s.start) + inner + s.text.slice(s.end), start: s.start, end: s.start + inner.length };
	}
	// A multi-line selection of code becomes a fenced block.
	if (before === "`" && selected.includes("\n")) {
		const block = "```\n" + selected + "\n```";
		return { text: s.text.slice(0, s.start) + block + s.text.slice(s.end), start: s.start + 4, end: s.start + 4 + selected.length };
	}
	const inner = selected || placeholder;
	const text = s.text.slice(0, s.start) + before + inner + after + s.text.slice(s.end);
	return { text, start: s.start + before.length, end: s.start + before.length + inner.length };
};

/** The start of the line holding `index`, and the end of the line holding `end`. */
const lineBounds = (text: string, start: number, end: number): [number, number] => {
	const from = text.lastIndexOf("\n", start - 1) + 1;
	let to = text.indexOf("\n", end);
	if (to < 0) to = text.length;
	return [from, to];
};

const LINE_PREFIX: Partial<Record<Format, (i: number) => string>> = {
	heading: () => "### ",
	quote: () => "> ",
	bullet: () => "- ",
	ordered: (i) => `${i + 1}. `,
	task: () => "- [ ] ",
};
const PREFIX_PATTERN: Partial<Record<Format, RegExp>> = {
	heading: /^#{1,6} /,
	quote: /^> ?/,
	bullet: /^[-*+] (?!\[[ xX]\] )/,
	ordered: /^\d+[.)] /,
	task: /^[-*+] \[[ xX]\] /,
};

/** Prefixes every selected line, or removes the prefix when every line has it already. */
const prefixLines = (s: TextState, format: Format): TextState => {
	const [from, to] = lineBounds(s.text, s.start, s.end);
	const lines = s.text.slice(from, to).split("\n");
	const pattern = PREFIX_PATTERN[format]!;
	const all = lines.every((l) => pattern.test(l));
	const next = lines.map((line, i) => (all ? line.replace(pattern, "") : LINE_PREFIX[format]!(i) + line.replace(/^(#{1,6} |> ?|[-*+] \[[ xX]\] |[-*+] |\d+[.)] )/, "")));
	const block = next.join("\n");
	const text = s.text.slice(0, from) + block + s.text.slice(to);
	if (lines.length === 1) {
		const delta = block.length - (to - from);
		return { text, start: Math.max(from, s.start + delta), end: Math.max(from, s.end + delta) };
	}
	return { text, start: from, end: from + block.length };
};

const link = (s: TextState): TextState => {
	const selected = s.text.slice(s.start, s.end);
	if (/^https?:\/\/\S+$/.test(selected)) {
		const text = s.text.slice(0, s.start) + `[](${selected})` + s.text.slice(s.end);
		return { text, start: s.start + 1, end: s.start + 1 };
	}
	const label = selected || "link text";
	const text = s.text.slice(0, s.start) + `[${label}](url)` + s.text.slice(s.end);
	const urlAt = s.start + label.length + 3;
	return { text, start: urlAt, end: urlAt + 3 };
};

export const applyFormat = (s: TextState, format: Format): TextState => {
	if (format === "link") return link(s);
	const w = WRAP[format];
	if (w) return wrap(s, ...w);
	return prefixLines(s, format);
};

/**
 * Pasting a URL over selected text makes it a link to that URL. Returns null when the paste
 * is not that, so the browser pastes as usual.
 */
export const pasteLink = (s: TextState, pasted: string): TextState | null => {
	const url = pasted.trim();
	const selected = s.text.slice(s.start, s.end);
	if (!selected || selected.includes("\n") || !/^https?:\/\/\S+$/.test(url) || /^https?:\/\//.test(selected)) return null;
	const text = s.text.slice(0, s.start) + `[${selected}](${url})` + s.text.slice(s.end);
	const end = s.start + selected.length + url.length + 4;
	return { text, start: end, end };
};

/**
 * Enter inside a list continues it with the next marker; Enter on an empty item ends the list.
 * Returns null when the caret is not in a list item.
 */
export const continueList = (s: TextState): TextState | null => {
	if (s.start !== s.end) return null;
	const from = s.text.lastIndexOf("\n", s.start - 1) + 1;
	const line = s.text.slice(from, s.start);
	const m = /^(\s*)([-*+] \[[ xX]\] |[-*+] |(\d+)([.)]) |> )/.exec(line);
	if (!m) return null;
	if (line.length === m[0].length) {
		const text = s.text.slice(0, from) + s.text.slice(s.start);
		return { text, start: from, end: from };
	}
	let marker = m[2]!;
	if (m[3]) marker = `${Number(m[3]) + 1}${m[4]} `;
	else if (/\[[ xX]\]/.test(marker)) marker = marker.replace(/\[[xX]\]/, "[ ]");
	const insert = "\n" + m[1] + marker;
	const text = s.text.slice(0, s.start) + insert + s.text.slice(s.end);
	const at = s.start + insert.length;
	return { text, start: at, end: at };
};
