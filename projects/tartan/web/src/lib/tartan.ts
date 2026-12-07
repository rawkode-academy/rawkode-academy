/**
 * Tartan as CSS: a sett is a sequence of coloured stripes, woven the same way across and down,
 * so where two stripes cross their colours blend. Two repeating gradients at right angles
 * draw the warp and weft at half opacity over the ground, and a fine 45° twill gives the cloth
 * its diagonal grain. Colours may be any CSS colour, `var(--colors-…)` included, so a pattern
 * follows the palette.
 */

export interface Stripe {
	colour: string;
	/** Width in px. */
	width: number;
}

const band = (stripes: Stripe[], angle: number, opacity: number): string => {
	let at = 0;
	const stops: string[] = [];
	for (const s of stripes) {
		const c = s.colour === "transparent" ? "transparent" : `color-mix(in srgb, ${s.colour} ${opacity}%, transparent)`;
		stops.push(`${c} ${at}px ${at + s.width}px`);
		at += s.width;
	}
	return `repeating-linear-gradient(${angle}deg, ${stops.join(", ")})`;
};

/** The CSS `background` for a sett over a ground colour. */
export const tartan = (ground: string, stripes: Stripe[], options: { opacity?: number; twill?: boolean } = {}): string => {
	const opacity = options.opacity ?? 55;
	const layers = [band(stripes, 90, opacity), band(stripes, 0, opacity)];
	if (options.twill !== false) {
		layers.unshift("repeating-linear-gradient(45deg, rgb(0 0 0 / 0.07) 0 1px, transparent 1px 3px)");
	}
	return `${layers.join(", ")}, ${ground}`;
};

/** Tartan's own sett, in the palette: the accent ground with madder, ochre and a dark guard. */
export const settStripes = (accent: string, red: string, yellow: string, dark: string): Stripe[] => [
	{ colour: "transparent", width: 6 },
	{ colour: dark, width: 8 },
	{ colour: "transparent", width: 3 },
	{ colour: red, width: 3 },
	{ colour: "transparent", width: 3 },
	{ colour: dark, width: 8 },
	{ colour: "transparent", width: 6 },
	{ colour: yellow, width: 1.5 },
	{ colour: accent, width: 0.5 },
];

/** The house tartan in the current palette's colours. */
export const HOUSE_TARTAN = tartan(
	"var(--colors-accent-solid)",
	settStripes("var(--colors-accent-solid)", "var(--colors-danger-solid)", "var(--colors-warning-solid)", "var(--colors-fg-default)"),
);
