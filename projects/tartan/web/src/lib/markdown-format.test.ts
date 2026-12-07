import { describe, expect, it } from "vitest";
import { applyFormat, continueList, pasteLink, type TextState } from "./markdown-format.ts";

/** Builds a state from text with `[` and `]` marking the selection (or `|` the caret). */
const at = (marked: string): TextState => {
	if (marked.includes("|")) {
		const i = marked.indexOf("|");
		return { text: marked.slice(0, i) + marked.slice(i + 1), start: i, end: i };
	}
	const start = marked.indexOf("[");
	const end = marked.indexOf("]") - 1;
	const text = marked.slice(0, start) + marked.slice(start + 1, end + 1) + marked.slice(end + 2);
	return { text, start, end };
};
const show = (s: TextState) =>
	s.start === s.end ? s.text.slice(0, s.start) + "|" + s.text.slice(s.start) : s.text.slice(0, s.start) + "[" + s.text.slice(s.start, s.end) + "]" + s.text.slice(s.end);

describe("applyFormat", () => {
	it("wraps a selection and unwraps it again", () => {
		const bold = applyFormat(at("say [hello] now"), "bold");
		expect(show(bold)).toBe("say **[hello]** now");
		expect(show(applyFormat(bold, "bold"))).toBe("say [hello] now");
	});
	it("unwraps a selection that includes its markers", () => {
		expect(show(applyFormat(at("[_hi_]"), "italic"))).toBe("[hi]");
	});
	it("inserts a placeholder at the caret", () => {
		expect(show(applyFormat(at("a |b"), "code"))).toBe("a `[code]`b");
	});
	it("fences a multi-line selection as code", () => {
		expect(applyFormat(at("[a\nb]"), "code").text).toBe("```\na\nb\n```");
	});
	it("prefixes every selected line and toggles it off", () => {
		const list = applyFormat(at("[one\ntwo]"), "bullet");
		expect(list.text).toBe("- one\n- two");
		expect(applyFormat(list, "bullet").text).toBe("one\ntwo");
	});
	it("numbers an ordered list and swaps one list kind for another", () => {
		expect(applyFormat(at("[- a\n- b]"), "ordered").text).toBe("1. a\n2. b");
		expect(applyFormat(at("[- a]"), "task").text).toBe("- [ ] a");
		expect(applyFormat({ text: "- [ ] a", start: 0, end: 7 }, "bullet").text).toBe("- a");
	});
	it("tells a task item from a bullet", () => {
		expect(applyFormat({ text: "- [ ] a", start: 0, end: 7 }, "task").text).toBe("a");
	});
	it("keeps the caret on its word when prefixing a line", () => {
		expect(show(applyFormat(at("ab|c"), "heading"))).toBe("### ab|c");
	});
	it("makes a link and selects the url to type over", () => {
		expect(show(applyFormat(at("[docs]"), "link"))).toBe("[docs]([url])");
		expect(show(applyFormat(at("[https://x.dev]"), "link"))).toBe("[|](https://x.dev)");
	});
});

describe("pasteLink", () => {
	it("links selected text to a pasted url", () => {
		expect(pasteLink(at("see [the docs]."), "https://tartan.dev")?.text).toBe("see [the docs](https://tartan.dev).");
	});
	it("leaves other pastes to the browser", () => {
		expect(pasteLink(at("see |"), "https://tartan.dev")).toBeNull();
		expect(pasteLink(at("[x]"), "not a url")).toBeNull();
	});
});

describe("continueList", () => {
	it("continues bullets, numbers and tasks", () => {
		expect(show(continueList(at("- a|"))!)).toBe("- a\n- |");
		expect(show(continueList(at("1. a|"))!)).toBe("1. a\n2. |");
		expect(continueList({ text: "- [x] a", start: 7, end: 7 })!.text).toBe("- [x] a\n- [ ] ");
		expect(show(continueList(at("  - a|"))!)).toBe("  - a\n  - |");
	});
	it("ends the list on an empty item", () => {
		expect(show(continueList(at("- a\n- |"))!)).toBe("- a\n|");
	});
	it("does nothing outside a list", () => {
		expect(continueList(at("plain|"))).toBeNull();
	});
});
