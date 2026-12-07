import { describe, expect, it } from "vitest";
import { modeOf, openPalette, palette, paletteShortcut, rank, score, termOf, type PaletteItem } from "./command-palette.ts";

const key = (init: KeyboardEventInit) => new KeyboardEvent("keydown", init);
const item = (title: string, section = "S", detail?: string): PaletteItem => ({
	id: `${section}:${title}`,
	section,
	title,
	detail,
	icon: "file",
	run: () => {},
});

describe("modes", () => {
	it("reads a leading > as command mode, and strips it from the term", () => {
		expect(modeOf("")).toBe("search");
		expect(modeOf("api")).toBe("search");
		expect(modeOf(">theme")).toBe("commands");
		expect(termOf("> theme ")).toBe("theme");
		expect(termOf(" api ")).toBe("api");
	});

	it("opens with > typed for commands and empty for search", () => {
		openPalette("commands");
		expect(palette).toEqual({ open: true, query: ">" });
		openPalette();
		expect(palette).toEqual({ open: true, query: "" });
	});
});

describe("paletteShortcut", () => {
	it("is Ctrl or Cmd K for search and with Shift for commands", () => {
		expect(paletteShortcut(key({ key: "k", ctrlKey: true }))).toBe("search");
		expect(paletteShortcut(key({ key: "k", metaKey: true }))).toBe("search");
		expect(paletteShortcut(key({ key: "K", ctrlKey: true, shiftKey: true }))).toBe("commands");
		// A non-Latin layout still sends the K key's code.
		expect(paletteShortcut(key({ key: "л", code: "KeyK", ctrlKey: true }))).toBe("search");
	});

	it("ignores other keys, Alt, and presses something already handled", () => {
		expect(paletteShortcut(key({ key: "k" }))).toBeNull();
		expect(paletteShortcut(key({ key: "j", ctrlKey: true }))).toBeNull();
		expect(paletteShortcut(key({ key: "k", ctrlKey: true, altKey: true }))).toBeNull();
		const handled = key({ key: "k", ctrlKey: true, cancelable: true });
		handled.preventDefault();
		expect(paletteShortcut(handled)).toBeNull();
	});
});

describe("score and rank", () => {
	it("needs every character in order", () => {
		expect(score("rdm", "README.md")).not.toBeNull();
		expect(score("mdr", "README.md")).toBeNull();
	});

	it("prefers substrings, then word starts, then scattered letters", () => {
		const sub = score("main", "src/main.rs")!;
		const starts = score("smr", "src/main.rs")!;
		const scattered = score("rcn", "src/main.rs")!;
		expect(sub).toBeGreaterThan(starts);
		expect(starts).toBeGreaterThan(scattered);
	});

	it("ranks within each section, keeping section order and a limit per section", () => {
		const items = [item("acme/web", "Repos"), item("acme/api", "Repos"), item("api.rs", "Files", "src/api.rs"), item("Home", "Pages")];
		expect(rank("api", items).map((i) => i.title)).toEqual(["acme/api", "api.rs"]);
		expect(rank("", items, 1).map((i) => i.title)).toEqual(["acme/web", "api.rs", "Home"]);
	});

	it("matches the detail when the title does not", () => {
		expect(rank("src", [item("api.rs", "Files", "src/api.rs")]).map((i) => i.title)).toEqual(["api.rs"]);
	});
});
