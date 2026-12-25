import { LABEL_HUES, type LabelHue } from "../theme/palette.ts";

/** FNV-1a: small, stable across browsers, and spreads short strings well. */
const hash = (text: string): number => {
	let h = 0x811c9dc5;
	for (let i = 0; i < text.length; i++) {
		h ^= text.charCodeAt(i);
		h = Math.imul(h, 0x01000193);
	}
	return h >>> 0;
};

/** The same hue for the same text, everywhere. */
export const hueOf = (text: string): LabelHue => LABEL_HUES[hash(text) % LABEL_HUES.length]!;
