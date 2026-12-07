import { expect, test } from "vitest";
import { hueOf, LABEL_HUES, optionHue } from "./hue.ts";

test("an option's hue is stable and one of the eight", () => {
	expect(hueOf("bug")).toBe(hueOf("bug"));
	expect(LABEL_HUES).toContain(hueOf("feature"));
});

test("options spread across hues rather than all sharing one", () => {
	const hues = new Set(["todo", "doing", "review", "done", "p1", "p2", "p3", "bug", "feature", "docs"].map(hueOf));
	expect(hues.size).toBeGreaterThanOrEqual(4);
});

test("a declared colour wins, and an unknown one is ignored", () => {
	expect(optionHue({ colors: { bug: "madder" } }, "bug")).toBe("madder");
	expect(optionHue({ colors: { bug: "chartreuse" } }, "bug")).toBe(hueOf("bug"));
	expect(optionHue({}, "bug")).toBe(hueOf("bug"));
});

test("options of one property get distinct hues while there are hues to go round", () => {
	const def = { options: ["bug", "feature", "docs"] };
	const hues = def.options.map((o) => optionHue(def, o));
	expect(new Set(hues).size).toBe(3);
	expect(optionHue(def, "bug")).toBe(hueOf("bug"));
});
