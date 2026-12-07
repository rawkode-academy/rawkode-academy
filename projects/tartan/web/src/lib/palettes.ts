/**
 * Colour palettes. Sett's semantic tokens (`--colors-bg-canvas`, `--colors-accent-solid`, …)
 * are CSS custom properties, so a palette is a set of values for them, per light and dark
 * mode, written into one style sheet and chosen by `data-palette` on the document. Each
 * palette is a few named colours; every token is derived from them, so adding a palette is a
 * dozen lines. "sett" is Panda's own values and needs no overrides.
 */

export type PaletteId = "rose-pine" | "catppuccin" | "nord" | "darcula" | "gruvbox" | "sett";

/** The colours a palette names in one mode. */
export interface Colours {
	/** The page, the cards on it, raised overlays and the sidebar. */
	base: string;
	surface: string;
	overlay: string;
	sidebar: string;
	text: string;
	/** Secondary and tertiary text. */
	subtext: string;
	muted: string;
	accent: string;
	red: string;
	orange: string;
	yellow: string;
	green: string;
	teal: string;
	blue: string;
	purple: string;
	pink: string;
}

export interface Palette {
	id: PaletteId;
	name: string;
	light: Colours;
	dark: Colours;
}

export const DEFAULT_PALETTE: PaletteId = "rose-pine";

export const PALETTES: Palette[] = [
	{
		id: "rose-pine",
		name: "Rosé Pine",
		// Dawn and Main, from rosepinetheme.com.
		light: {
			base: "#faf4ed", surface: "#fffaf3", overlay: "#fffaf3", sidebar: "#f2e9e1",
			text: "#575279", subtext: "#797593", muted: "#9893a5",
			accent: "#907aa9", red: "#b4637a", orange: "#d7827e", yellow: "#ea9d34", green: "#286983",
			teal: "#56949f", blue: "#286983", purple: "#907aa9", pink: "#d7827e",
		},
		dark: {
			base: "#191724", surface: "#1f1d2e", overlay: "#26233a", sidebar: "#16141f",
			text: "#e0def4", subtext: "#908caa", muted: "#6e6a86",
			accent: "#c4a7e7", red: "#eb6f92", orange: "#ebbcba", yellow: "#f6c177", green: "#9ccfd8",
			teal: "#9ccfd8", blue: "#31748f", purple: "#c4a7e7", pink: "#ebbcba",
		},
	},
	{
		id: "catppuccin",
		name: "Catppuccin",
		// Latte and Mocha.
		light: {
			base: "#eff1f5", surface: "#ffffff", overlay: "#ffffff", sidebar: "#e6e9ef",
			text: "#4c4f69", subtext: "#5c5f77", muted: "#7c7f93",
			accent: "#8839ef", red: "#d20f39", orange: "#fe640b", yellow: "#df8e1d", green: "#40a02b",
			teal: "#179299", blue: "#1e66f5", purple: "#8839ef", pink: "#ea76cb",
		},
		dark: {
			base: "#1e1e2e", surface: "#24273a", overlay: "#313244", sidebar: "#181825",
			text: "#cdd6f4", subtext: "#bac2de", muted: "#9399b2",
			accent: "#cba6f7", red: "#f38ba8", orange: "#fab387", yellow: "#f9e2af", green: "#a6e3a1",
			teal: "#94e2d5", blue: "#89b4fa", purple: "#cba6f7", pink: "#f5c2e7",
		},
	},
	{
		id: "nord",
		name: "Nord",
		light: {
			base: "#eceff4", surface: "#f8f9fb", overlay: "#ffffff", sidebar: "#e5e9f0",
			text: "#2e3440", subtext: "#4c566a", muted: "#6b7588",
			accent: "#5e81ac", red: "#bf616a", orange: "#d08770", yellow: "#c39a3e", green: "#7d9a5f",
			teal: "#5f9a99", blue: "#5e81ac", purple: "#b48ead", pink: "#b48ead",
		},
		dark: {
			base: "#2e3440", surface: "#3b4252", overlay: "#434c5e", sidebar: "#2a2f3a",
			text: "#eceff4", subtext: "#d8dee9", muted: "#9aa5b8",
			accent: "#88c0d0", red: "#bf616a", orange: "#d08770", yellow: "#ebcb8b", green: "#a3be8c",
			teal: "#8fbcbb", blue: "#81a1c1", purple: "#b48ead", pink: "#b48ead",
		},
	},
	{
		id: "darcula",
		name: "Darcula",
		// IntelliJ Light and Darcula.
		light: {
			base: "#f7f8fa", surface: "#ffffff", overlay: "#ffffff", sidebar: "#f0f1f3",
			text: "#1e1f22", subtext: "#494b57", muted: "#6c707e",
			accent: "#3574f0", red: "#db3b4b", orange: "#c7662b", yellow: "#a47a0d", green: "#208a3c",
			teal: "#17837e", blue: "#3574f0", purple: "#871094", pink: "#b5288c",
		},
		dark: {
			base: "#2b2b2b", surface: "#313335", overlay: "#3c3f41", sidebar: "#262626",
			text: "#bbc4cf", subtext: "#a9b7c6", muted: "#808a96",
			accent: "#4a88c7", red: "#ff6b68", orange: "#cc7832", yellow: "#ffc66d", green: "#6a8759",
			teal: "#629755", blue: "#6897bb", purple: "#9876aa", pink: "#c77dbb",
		},
	},
	{
		id: "gruvbox",
		name: "Gruvbox",
		light: {
			base: "#fbf1c7", surface: "#fdf6dc", overlay: "#fffaea", sidebar: "#f2e5bc",
			text: "#3c3836", subtext: "#504945", muted: "#7c6f64",
			accent: "#076678", red: "#9d0006", orange: "#af3a03", yellow: "#b57614", green: "#79740e",
			teal: "#427b58", blue: "#076678", purple: "#8f3f71", pink: "#8f3f71",
		},
		dark: {
			base: "#282828", surface: "#32302f", overlay: "#3c3836", sidebar: "#1d2021",
			text: "#ebdbb2", subtext: "#d5c4a1", muted: "#a89984",
			accent: "#83a598", red: "#fb4934", orange: "#fe8019", yellow: "#fabd2f", green: "#b8bb26",
			teal: "#8ec07c", blue: "#83a598", purple: "#d3869b", pink: "#d3869b",
		},
	},
	{
		id: "sett",
		name: "Sett",
		// Tartan's own: warm stone, loden, madder and ochre. Panda's defaults; listed for the picker.
		light: {
			base: "#fbfaf8", surface: "#ffffff", overlay: "#ffffff", sidebar: "#f5f2ed",
			text: "#1f1b17", subtext: "#5e564d", muted: "#726960",
			accent: "#1f6b4f", red: "#b4362c", orange: "#a4542a", yellow: "#a86a0c", green: "#2f7d4a",
			teal: "#5b7a2e", blue: "#2f5e8c", purple: "#6b4f8a", pink: "#a4542a",
		},
		dark: {
			base: "#131211", surface: "#1a1816", overlay: "#24201d", sidebar: "#171514",
			text: "#f2ede6", subtext: "#b5aba0", muted: "#948a7f",
			accent: "#4fb38a", red: "#f08a7e", orange: "#e59a72", yellow: "#e9b754", green: "#6fc08a",
			teal: "#a9c77a", blue: "#8ab4e0", purple: "#b9a3d6", pink: "#e59a72",
		},
	},
];

export const paletteOf = (id: string | undefined): Palette =>
	PALETTES.find((p) => p.id === id) ?? PALETTES.find((p) => p.id === DEFAULT_PALETTE)!;

const mix = (a: string, pct: number, b: string) => `color-mix(in oklab, ${a} ${pct}%, ${b})`;
const alpha = (c: string, pct: number) => `color-mix(in srgb, ${c} ${pct}%, transparent)`;

/** Relative luminance of a #rrggbb colour, for picking text that reads on it. */
export const luminance = (hex: string): number => {
	const n = parseInt(hex.slice(1), 16);
	const lin = (v: number) => {
		const c = v / 255;
		return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
	};
	return 0.2126 * lin((n >> 16) & 255) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255);
};

/** The label hues Sett names, in the palette's own colours. */
const HUES = (c: Colours): Record<string, string> => ({
	loden: c.green,
	madder: c.red,
	ochre: c.yellow,
	woad: c.blue,
	heather: c.purple,
	moss: c.teal,
	rust: c.orange,
	slate: c.muted,
});

/** Every Sett token, as CSS custom properties, for one mode of a palette. */
export const tokensFor = (c: Colours, dark: boolean): Record<string, string> => {
	// Readable text in a hue: darker than the hue on a light page, the hue itself on a dark one.
	const fg = (hue: string) => (dark ? hue : mix(hue, 78, c.text));
	const onSolid = (hue: string) => (luminance(hue) > 0.36 ? c.base : "#ffffff");
	const tone = (name: string, hue: string) => ({
		[`--colors-${name}-solid`]: hue,
		[`--colors-${name}-fg`]: fg(hue),
		[`--colors-${name}-subtle`]: alpha(hue, dark ? 16 : 13),
		[`--colors-${name}-border`]: alpha(hue, dark ? 38 : 34),
	});
	const vars: Record<string, string> = {
		"--colors-bg-canvas": c.base,
		"--colors-bg-surface": c.surface,
		"--colors-bg-raised": c.overlay,
		"--colors-bg-sidebar": c.sidebar,
		"--colors-bg-subtle": mix(c.text, dark ? 6 : 4, c.base),
		"--colors-bg-muted": mix(c.text, dark ? 12 : 9, c.base),
		"--colors-bg-lane": mix(c.text, dark ? 3 : 4, c.base),
		"--colors-bg-hover": alpha(c.text, dark ? 7 : 5),
		"--colors-bg-active": alpha(c.text, dark ? 11 : 8),
		"--colors-bg-scrim": dark ? "rgb(0 0 0 / 0.6)" : alpha(c.text, 30),
		"--colors-fg-default": c.text,
		"--colors-fg-muted": c.subtext,
		"--colors-fg-subtle": c.muted,
		"--colors-border-default": mix(c.text, dark ? 14 : 12, c.base),
		"--colors-border-subtle": mix(c.text, dark ? 8 : 7, c.base),
		"--colors-border-strong": mix(c.text, dark ? 24 : 22, c.base),
		"--colors-focus": c.accent,
		"--colors-accent-solid": c.accent,
		"--colors-accent-emphasis": mix(c.accent, 85, dark ? "#ffffff" : "#000000"),
		"--colors-accent-contrast": onSolid(c.accent),
		"--colors-accent-fg": fg(c.accent),
		"--colors-accent-subtle": alpha(c.accent, dark ? 16 : 12),
		"--colors-accent-border": alpha(c.accent, dark ? 38 : 34),
		"--colors-accent-ring": alpha(c.accent, 32),
		...tone("success", c.green),
		...tone("danger", c.red),
		"--colors-danger-emphasis": mix(c.red, 85, dark ? "#ffffff" : "#000000"),
		"--colors-danger-contrast": onSolid(c.red),
		...tone("warning", c.yellow),
		...tone("info", c.blue),
		"--colors-closed": c.purple,
		"--colors-closed-fg": fg(c.purple),
		"--colors-closed-subtle": alpha(c.purple, dark ? 16 : 12),
		// The dyes of the mark and the stripe, and the tartan pattern.
		"--colors-dye-loden": c.accent,
		"--colors-dye-loden-deep": mix(c.accent, 70, c.base),
		"--colors-dye-madder": c.red,
		"--colors-dye-ochre": c.yellow,
		"--colors-sett-ground": c.accent,
		"--colors-sett-madder": c.red,
		"--colors-sett-ochre": c.yellow,
	};
	for (const [name, hue] of Object.entries(HUES(c))) {
		vars[`--colors-label-${name}-solid`] = hue;
		vars[`--colors-label-${name}-fg`] = fg(hue);
		vars[`--colors-label-${name}-bg`] = alpha(hue, dark ? 16 : 13);
		vars[`--colors-label-${name}-border`] = alpha(hue, dark ? 34 : 30);
	}
	return vars;
};

const block = (selector: string, vars: Record<string, string>) =>
	`${selector}{${Object.entries(vars).map(([k, v]) => `${k}:${v}`).join(";")}}`;

/** The style sheet for every palette but Sett, keyed by `data-palette` and `data-theme`. */
export const paletteCss = (): string =>
	PALETTES.filter((p) => p.id !== "sett")
		.flatMap((p) => [
			block(`html[data-palette="${p.id}"][data-theme="light"]`, tokensFor(p.light, false)),
			block(`html[data-palette="${p.id}"][data-theme="dark"]`, tokensFor(p.dark, true)),
		])
		.join("\n");

/** Writes the palettes' style sheet once and selects the palette on the document. */
export const applyPalette = (id: string): void => {
	if (typeof document === "undefined") return;
	if (!document.getElementById("tartan-palettes")) {
		const style = document.createElement("style");
		style.id = "tartan-palettes";
		style.textContent = paletteCss();
		document.head.append(style);
	}
	document.documentElement.dataset.palette = paletteOf(id).id;
};
