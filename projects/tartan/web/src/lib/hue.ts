/**
 * Label hues: the eight categorical dyes of the Sett design system. A select option gets one
 * deterministically from its value, so the same option is the same colour on every page and
 * every board, unless its property declares a colour for it.
 */

import type { PropertyDef } from "./types.ts";

export const LABEL_HUES = ["loden", "madder", "ochre", "woad", "heather", "moss", "rust", "slate"] as const;

export type LabelHue = (typeof LABEL_HUES)[number];

const isHue = (value: unknown): value is LabelHue =>
	typeof value === "string" && (LABEL_HUES as readonly string[]).includes(value);

/** FNV-1a: small, stable across sessions and browsers, and well spread for short strings. */
const hash = (text: string): number => {
	let h = 0x811c9dc5;
	for (let i = 0; i < text.length; i++) {
		h ^= text.charCodeAt(i);
		h = Math.imul(h, 0x01000193);
	}
	return h >>> 0;
};

/** The hue for any text, by its hash. */
export const hueOf = (text: string): LabelHue => LABEL_HUES[hash(text) % LABEL_HUES.length]!;

/**
 * The hue of a select option: the colour its property declares, else one by the option's
 * value. Within one property, an option whose hue another option already took (in option
 * order) moves to the next free hue, so a short list of options never shares a colour.
 */
export const optionHue = (def: Pick<PropertyDef, "colors" | "options">, option: string): LabelHue => {
	const declared = def.colors?.[option];
	if (isHue(declared)) return declared;
	const options = def.options ?? [];
	if (!options.includes(option)) return hueOf(option);
	const taken = new Set<LabelHue>();
	for (const other of options) if (isHue(def.colors?.[other])) taken.add(def.colors![other] as LabelHue);
	for (const other of options) {
		if (isHue(def.colors?.[other])) continue;
		let index = LABEL_HUES.indexOf(hueOf(other));
		for (let step = 0; step < LABEL_HUES.length && taken.has(LABEL_HUES[index]!); step++) {
			index = (index + 1) % LABEL_HUES.length;
		}
		const hue = LABEL_HUES[index]!;
		if (other === option) return hue;
		taken.add(hue);
	}
	return hueOf(option);
};
