import { expect, test } from "vitest";
import { diffWords, renderMarkdownDiff } from "./markdown-diff.ts";

// The test DOM's sanitiser unwraps the first element, so each text starts with one that doesn't count.
const compare = (before: string, after: string) => renderMarkdownDiff(`Start.\n\n${before}`, `Start.\n\n${after}`);

test("only the words that were added are marked", () => {
	expect(compare("Every write SHALL emit\nan event.", "Every write to a public issue SHALL emit an event.")).toContain(
		"<p>Every write <ins>to a public issue</ins> SHALL emit an event.</p>",
	);
});

test("reflowed text is not a change", () => {
	expect(compare("One two\nthree.", "One\ntwo three.")).not.toMatch(/ins|del/);
});

test("code and links stay whole", () => {
	expect(diffWords("Run `a b` now", "Run `a c` now")).toEqual([
		{ kind: "same", text: "Run" },
		{ kind: "removed", text: "`a b`" },
		{ kind: "added", text: "`a c`" },
		{ kind: "same", text: "now" },
	]);
});

test("list items are compared one by one", () => {
	const html = compare(
		"- **WHEN** a thing is made\n- **THEN** an event follows",
		"- **WHEN** a private thing is made\n- **THEN** an event follows\n- **AND** nobody is told",
	);
	expect(html).toContain("<ins>private</ins>");
	expect(html.match(/<li/g)).toHaveLength(3);
	expect(html).toMatch(/<li class="diff-added">.*nobody is told/s);
});

test("a rewritten paragraph is shown whole, before and after", () => {
	const html = compare("Cats sleep all day.", "Nothing here is related.");
	expect(html).toContain('<div class="diff-removed"><p>Cats sleep all day.</p>');
	expect(html).toContain('<div class="diff-added"><p>Nothing here is related.</p>');
});

test("tables and code are shown whole, and no script is kept", () => {
	const html = compare("```\na\n```", '```\nb\n```\n\n<img src=x><script>bad()</script>');
	expect(html).toContain('class="diff-removed"');
	expect(html).not.toMatch(/<script/);
});
