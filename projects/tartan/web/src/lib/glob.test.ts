import { expect, test } from "vitest";
import { globMatches } from "./glob.ts";

test("a pattern without a slash matches the file name anywhere", () => {
	expect(globMatches("*.md", "README.md")).toBe(true);
	expect(globMatches("*.md", "docs/guide.md")).toBe(true);
	expect(globMatches("*.md", "docs/guide.mdx")).toBe(false);
	expect(globMatches("Cargo.toml", "crates/api/Cargo.toml")).toBe(true);
});

test("a pattern with a slash matches the whole path; * stays in a directory, ** crosses", () => {
	expect(globMatches("docs/*.md", "docs/guide.md")).toBe(true);
	expect(globMatches("docs/*.md", "docs/a/guide.md")).toBe(false);
	expect(globMatches("docs/**/*.md", "docs/guide.md")).toBe(true);
	expect(globMatches("docs/**/*.md", "docs/a/b/guide.md")).toBe(true);
	expect(globMatches("docs/**/*.md", "src/guide.md")).toBe(false);
});

test("? and classes match one character", () => {
	expect(globMatches("file?.txt", "file1.txt")).toBe(true);
	expect(globMatches("file?.txt", "file10.txt")).toBe(false);
	expect(globMatches("*.[ch]", "lib.c")).toBe(true);
	expect(globMatches("*.[!ch]", "lib.c")).toBe(false);
	expect(globMatches("a.b", "aXb")).toBe(false);
});
