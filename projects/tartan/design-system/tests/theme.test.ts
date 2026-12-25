// @vitest-environment node
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/** `npm test` runs `panda build` first, so this reads what ships. */
const css = readFileSync(new URL("../styled-system/styles.css", import.meta.url), "utf8");
const defined = new Set([...css.matchAll(/(--[\w-]+):/g)].map((m) => m[1]!));

/** What Tartan promises to extension-rendered UI, from web/README.md, and what the web app's styles name. */
const contract = [
	...["canvas", "surface", "subtle", "muted", "raised", "lane", "sidebar", "hover", "active", "scrim"].map((n) => `--colors-bg-${n}`),
	...["default", "muted", "subtle"].map((n) => `--colors-fg-${n}`),
	...["default", "subtle", "strong"].map((n) => `--colors-border-${n}`),
	"--colors-focus",
	...["solid", "emphasis", "contrast", "fg", "subtle", "border", "ring"].map((n) => `--colors-accent-${n}`),
	...["success", "danger", "warning", "info"].flatMap((tone) => ["solid", "fg", "subtle", "border"].map((n) => `--colors-${tone}-${n}`)),
	"--colors-danger-emphasis",
	"--colors-danger-contrast",
	"--colors-closed",
	"--colors-closed-fg",
	"--colors-closed-subtle",
	...["loden", "madder", "ochre", "woad", "heather", "moss", "rust", "slate"].flatMap((hue) => ["solid", "fg", "bg", "border"].map((n) => `--colors-label-${hue}-${n}`)),
	"--fonts-body",
	"--fonts-mono",
	...["xs", "sm", "md", "lg", "xl", "2xl", "3xl"].map((n) => `--font-sizes-${n}`),
	...["xs", "sm", "md", "lg", "xl", "full"].map((n) => `--radii-${n}`),
	...["xs", "sm", "md", "lg", "overlay", "dialog"].map((n) => `--shadows-${n}`),
	"--durations-fast",
	"--durations-normal",
	"--easings-default",
	"--gradients-sett",
];

describe("the theming contract", () => {
	it.each(contract)("defines %s", (name) => expect(defined).toContain(name));
});

describe("the style sheet", () => {
	it("uses only custom properties that something sets", () => {
		const used = new Set([...css.matchAll(/var\((--(?:colors|sizes|spacing|font-sizes|radii|shadows|durations|easings|fonts|z-index|animations)-[\w\\.-]+)/g)].map((m) => m[1]!.replaceAll("\\", "")));
		const set = new Set([...css.matchAll(/(--[\w\\.-]+):/g)].map((m) => m[1]!.replaceAll("\\", "")));
		expect([...used].filter((name) => !set.has(name))).toEqual([]);
	});
	it("has no space or size that missed the scale", () => {
		// Panda writes a step it doesn't know as that many pixels: "8.5" becomes 8.5px, not 34px.
		const written = [...css.matchAll(/^\s*((?:min-|max-)?(?:width|height)|margin[\w-]*|padding[\w-]*|(?:row-|column-)?gap|top|left|right|bottom|inset[\w-]*): (-?[\d.]+)px;/gm)];
		const meant = new Set([0, 1, 2, 3, 4]);
		expect(written.length).toBeGreaterThan(0);
		expect(written.filter((m) => !meant.has(Math.abs(Number(m[2])))).map((m) => m[0].trim())).toEqual([]);
	});
});
