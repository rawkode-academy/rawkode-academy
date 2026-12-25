import { describe, expect, it } from "vitest";
import { hues, type Pair, palette as p } from "../src/theme/palette.ts";

const channel = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);
const luminance = (hex: string) => {
	const n = Number.parseInt(hex.slice(1), 16);
	const [r, g, b] = [n >> 16, (n >> 8) & 255, n & 255].map((c) => channel(c / 255)) as [number, number, number];
	return 0.2126 * r + 0.7152 * g + 0.0722 * b;
};
const contrast = (a: string, b: string) => {
	const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
	return (hi + 0.05) / (lo + 0.05);
};

const themes = [["light", 0], ["dark", 1]] as const;
const every = (texts: Record<string, Pair>, grounds: Record<string, Pair>, least: number) => {
	for (const [theme, i] of themes)
		for (const [text, a] of Object.entries(texts))
			for (const [ground, b] of Object.entries(grounds))
				it(`${text} on ${ground}, ${theme}`, () => expect(contrast(a[i], b[i])).toBeGreaterThanOrEqual(least));
};

const planes = { paper: p.paper, mist: p.mist, field: p.field, raised: p.raised, haar: p.haar };

describe("text is at least 4.5:1", () => {
	every({ ink: p.ink, slate: p.slate, loch: p.loch, heather: p.heather, moss: p.moss, gorse: p.gorse, rowan: p.rowan }, { ...planes, lichen: p.lichen }, 4.5);
	every({ ink: p.ink, slate: p.slate }, { shingle: p.shingle, lochPale: p.lochPale, mossPale: p.mossPale, gorsePale: p.gorsePale, rowanPale: p.rowanPale, heatherPale: p.heatherPale }, 4.5);
	every({ onFill: p.onFill }, { loch: p.loch, lochDeep: p.lochDeep, rowan: p.rowan, rowanDeep: p.rowanDeep }, 4.5);
	every({ loch: p.loch }, { lochPale: p.lochPale }, 4.5);
	every({ moss: p.moss }, { mossPale: p.mossPale }, 4.5);
	every({ gorse: p.gorse }, { gorsePale: p.gorsePale }, 4.5);
	every({ rowan: p.rowan }, { rowanPale: p.rowanPale }, 4.5);
	every({ heather: p.heather }, { heatherPale: p.heatherPale }, 4.5);
	for (const [name, hue] of Object.entries(hues)) every({ [name]: hue.fg }, { "its own ground": hue.bg }, 4.5);
});

describe("marks and edges that mean something are at least 3:1", () => {
	every({ slate: p.slate, loch: p.loch }, { ...planes }, 3);
	every(Object.fromEntries(Object.entries(hues).map(([name, hue]) => [name, hue.solid])), planes, 3);
});
