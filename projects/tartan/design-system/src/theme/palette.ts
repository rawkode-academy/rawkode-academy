/**
 * Tartan's colours, named after where they come from: a loch, heather, moss, gorse, rowan
 * berries, lichen and mist. Each is a pair, light then dark.
 *
 * Colour carries meaning and nothing else does the same job: loch is what you can press or
 * what is open, heather is folders and what has landed, moss passed, gorse waits, rowan
 * failed, lichen is the thing you have picked. Most of a page is ink on paper or mist.
 *
 * tests/contrast.test.ts holds every pair of text and ground to 4.5:1.
 */
export type Pair = readonly [light: string, dark: string];

export const palette = {
	/** The page: the thing you came for. */
	paper: ["#FCFDFC", "#161C1F"],
	/** The other side of the page: the work around it. */
	mist: ["#E8EFEF", "#1D2529"],
	/** Controls on either side. */
	field: ["#FFFFFF", "#161C1F"],
	/** Menus and dialogs, above both sides. */
	raised: ["#FFFFFF", "#222B2F"],
	/** A quiet fill: skipped lines, a table's head, a pressed key. */
	haar: ["#F0F4F3", "#1C2427"],
	shingle: ["#DCE5E4", "#2C373C"],
	ink: ["#1C262B", "#E3E9E8"],
	slate: ["#54626A", "#A0AEB2"],
	/** Hairlines, and the same line when it has to be noticed. */
	line: ["#D3DCDB", "#344045"],
	lineStrong: ["#8A999C", "#66767B"],
	loch: ["#1B5A6E", "#86C3D4"],
	lochDeep: ["#144757", "#A3D3E0"],
	lochPale: ["#E0ECEF", "#20343B"],
	heather: ["#75507E", "#CBA2D4"],
	heatherPale: ["#E9DFEC", "#3B3040"],
	moss: ["#3B6831", "#97C483"],
	mossPale: ["#E4F0E1", "#1E3325"],
	gorse: ["#7A5A00", "#E2B84E"],
	gorsePale: ["#F6EDCF", "#38301A"],
	rowan: ["#A93226", "#F0917F"],
	rowanDeep: ["#8A261C", "#F5AB9D"],
	rowanPale: ["#F8E6E2", "#3E2725"],
	lichen: ["#E4EACB", "#363D27"],
	/** Text on loch or rowan when they fill a button. */
	onFill: ["#FFFFFF", "#0F181B"],
} as const satisfies Record<string, Pair>;

/**
 * Eight categorical hues for labels, options and people. The names are Tartan's published
 * contract (`--colors-label-<hue>-solid`), so they stay even where the colour has moved.
 */
export const hues = {
	loden: { solid: ["#26705A", "#74BFA3"], fg: ["#1E5F4B", "#8FCDB4"], bg: ["#DFEEE8", "#1C332B"] },
	madder: { solid: ["#A93226", "#F0917F"], fg: ["#962B21", "#F29E8E"], bg: ["#F8E6E2", "#3E2725"] },
	ochre: { solid: ["#9A7100", "#E2B84E"], fg: ["#6F5200", "#E2B84E"], bg: ["#F6EDCF", "#38301A"] },
	woad: { solid: ["#34608F", "#92B7E2"], fg: ["#2D547E", "#A3C2E8"], bg: ["#E3ECF6", "#212F40"] },
	heather: { solid: ["#75507E", "#CBA2D4"], fg: ["#694771", "#CBA2D4"], bg: ["#EFE6F1", "#3B3040"] },
	moss: { solid: ["#3B6831", "#97C483"], fg: ["#355E2C", "#97C483"], bg: ["#E4F0E1", "#1E3325"] },
	rust: { solid: ["#9C4C22", "#E4A07C"], fg: ["#84401D", "#E8AA89"], bg: ["#F7E8DE", "#3D2A20"] },
	slate: { solid: ["#54626A", "#A0AEB2"], fg: ["#465359", "#B1BDC0"], bg: ["#E3E9EB", "#2A3439"] },
} as const satisfies Record<string, { solid: Pair; fg: Pair; bg: Pair }>;

export type LabelHue = keyof typeof hues;
export const LABEL_HUES = Object.keys(hues) as LabelHue[];

/** `#1B5A6E` and 0.3 to `rgb(27 90 110 / 0.3)`. */
export const alpha = (hex: string, a: number): string => {
	const n = Number.parseInt(hex.slice(1), 16);
	return `rgb(${(n >> 16) & 255} ${(n >> 8) & 255} ${n & 255} / ${a})`;
};
