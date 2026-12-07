import { describe, expect, it } from "vitest";
import { luminance, paletteCss, paletteOf, PALETTES, tokensFor } from "./palettes.ts";

describe("palettes", () => {
	it("defaults to Rosé Pine for an unknown id", () => {
		expect(paletteOf("nope").id).toBe("rose-pine");
	});
	it("sets every semantic token and label hue in both modes", () => {
		for (const p of PALETTES) {
			for (const [c, dark] of [[p.light, false], [p.dark, true]] as const) {
				const vars = tokensFor(c, dark);
				for (const name of ["bg-canvas", "fg-default", "border-default", "accent-solid", "accent-contrast", "danger-fg", "label-madder-bg"]) {
					expect(vars[`--colors-${name}`], `${p.id} ${name}`).toBeTruthy();
				}
			}
		}
	});
	it("keeps text readable: light modes have dark text, dark modes light text", () => {
		for (const p of PALETTES) {
			expect(luminance(p.light.text)).toBeLessThan(luminance(p.light.base));
			expect(luminance(p.dark.text)).toBeGreaterThan(luminance(p.dark.base));
		}
	});
	it("writes a block per palette and mode, leaving Sett to Panda's own tokens", () => {
		const css = paletteCss();
		expect(css).toContain('html[data-palette="rose-pine"][data-theme="dark"]');
		expect(css).toContain('html[data-palette="nord"][data-theme="light"]');
		expect(css).not.toContain('data-palette="sett"');
	});
});
