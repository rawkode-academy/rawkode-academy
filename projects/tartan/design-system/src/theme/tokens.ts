import { alpha, hues, palette, type Pair } from "./palette.ts";

/**
 * The type scale, in rem so it follows the reader's own text size. Each size brings its line
 * height. `control` is for buttons and fields, `code` and `log` for the two kinds of mono.
 */
export const TYPE = {
	xs: ["0.8125rem", "1.125rem"],
	sm: ["0.90625rem", "1.3125rem"],
	control: ["0.9375rem", "1.25rem"],
	md: ["1rem", "1.5rem"],
	lg: ["1.0625rem", "1.6875rem"],
	xl: ["1.3125rem", "1.75rem"],
	"2xl": ["1.4375rem", "1.875rem"],
	"3xl": ["1.75rem", "2.125rem"],
	code: ["0.84375rem", "1.5rem"],
	log: ["0.8125rem", "1.4375rem"],
} as const;

const token = <V>(value: V) => ({ value });
const each = <K extends string, V, R>(from: Record<K, V>, to: (value: V, key: K) => R) =>
	Object.fromEntries(Object.entries(from).map(([k, v]) => [k, to(v as V, k as K)])) as Record<K, R>;

/** Steps between Panda's own that the pages are set on. */
const STEPS = { "1.25": "0.3125rem", "1.75": "0.4375rem", "6.5": "1.625rem", "7.5": "1.875rem", "8.5": "2.125rem", "15": "3.75rem" };

export const tokens = {
	spacing: each(STEPS, token),
	sizes: each(STEPS, token),
	fontSizes: each(TYPE, ([size]) => token(size)),
	fonts: {
		body: token("'Atkinson Hyperlegible Next Variable', 'Atkinson Hyperlegible Next', system-ui, sans-serif"),
		mono: token("'Atkinson Hyperlegible Mono Variable', 'Atkinson Hyperlegible Mono', ui-monospace, monospace"),
	},
	radii: {
		xs: token("2px"),
		sm: token("3px"),
		md: token("4px"),
		lg: token("6px"),
		xl: token("6px"),
		full: token("9999px"),
	},
	durations: { fast: token("100ms"), normal: token("160ms"), slow: token("240ms") },
	easings: {
		default: token("cubic-bezier(0.2, 0, 0, 1)"),
		out: token("cubic-bezier(0.16, 1, 0.3, 1)"),
		in: token("cubic-bezier(0.4, 0, 1, 1)"),
	},
	/** Stacking, lowest first. */
	zIndex: each({ base: 0, raised: 1, sticky: 20, header: 30, overlay: 50, modal: 60, popover: 70, toast: 80, tooltip: 90 }, token),
	animations: {
		fadeIn: token("fadeIn {durations.fast} {easings.out}"),
		popIn: token("popIn {durations.fast} {easings.out}"),
		dialogIn: token("dialogIn {durations.normal} {easings.out}"),
		sheetIn: token("sheetIn {durations.slow} {easings.out}"),
		sheetUp: token("sheetUp {durations.slow} {easings.out}"),
	},
};

export const keyframes = {
	fadeIn: { from: { opacity: 0 }, to: { opacity: 1 } },
	popIn: { from: { opacity: 0, transform: "translateY(-4px)" }, to: { opacity: 1, transform: "none" } },
	dialogIn: { from: { opacity: 0, transform: "translateY(8px)" }, to: { opacity: 1, transform: "none" } },
	sheetIn: { from: { transform: "translateX(100%)" }, to: { transform: "none" } },
	sheetUp: { from: { transform: "translateY(100%)" }, to: { transform: "none" } },
};

const pair = ([base, dark]: Pair) => ({ value: { base, _dark: dark } });
/** The same colour let through: a border or ring that sits on any ground. */
const veil = ([base, dark]: Pair, light: number, night = light) => ({ value: { base: alpha(base, light), _dark: alpha(dark, night) } });
const p = palette;

/**
 * Semantic colours. Every name under bg, fg, border, focus, accent, success, danger, warning,
 * info, closed, label and sett is published to extensions as `--colors-…`: rename one only
 * with a migration.
 */
const colors = {
	bg: {
		canvas: pair(p.paper),
		work: pair(p.mist),
		surface: pair(p.field),
		raised: pair(p.raised),
		subtle: pair(p.haar),
		muted: pair(p.shingle),
		selected: pair(p.lichen),
		lane: pair(p.mist),
		sidebar: pair(p.mist),
		hover: veil(p.ink, 0.05, 0.07),
		active: veil(p.ink, 0.09, 0.12),
		scrim: { value: { base: "rgb(20 32 38 / 0.36)", _dark: "rgb(0 0 0 / 0.6)" } },
	},
	fg: { default: pair(p.ink), muted: pair(p.slate), subtle: pair(p.slate) },
	border: { default: pair(p.line), subtle: pair(p.line), strong: pair(p.lineStrong) },
	focus: pair(p.loch),
	accent: {
		solid: pair(p.loch),
		emphasis: pair(p.lochDeep),
		contrast: pair(p.onFill),
		fg: pair(p.loch),
		subtle: pair(p.lochPale),
		border: veil(p.loch, 0.35),
		ring: veil(p.loch, 0.28),
	},
	success: { solid: pair(p.moss), fg: pair(p.moss), subtle: pair(p.mossPale), border: veil(p.moss, 0.35) },
	warning: { solid: pair(p.gorse), fg: pair(p.gorse), subtle: pair(p.gorsePale), border: veil(p.gorse, 0.35) },
	danger: {
		solid: pair(p.rowan),
		emphasis: pair(p.rowanDeep),
		contrast: pair(p.onFill),
		fg: pair(p.rowan),
		subtle: pair(p.rowanPale),
		border: veil(p.rowan, 0.4),
	},
	info: { solid: pair(p.loch), fg: pair(p.loch), subtle: pair(p.lochPale), border: veil(p.loch, 0.35) },
	closed: { DEFAULT: pair(p.heather), fg: pair(p.heather), subtle: pair(p.heatherPale) },
	diff: { added: pair(p.mossPale), removed: pair(p.rowanPale), skipped: pair(p.haar) },
	/** The woven activity graph: threads of loch, lichen weekends, a heather line a month. */
	weave: { ground: pair(p.paper), thread: pair(p.loch), weekend: pair(p.lichen), month: pair(p.heather) },
	label: each(hues, (h) => ({ solid: pair(h.solid), fg: pair(h.fg), bg: pair(h.bg), border: veil(h.solid, 0.3, 0.34) })),
	/** Stripes for anything that still draws the old sett. */
	sett: { ground: pair(p.loch), madder: pair(p.rowan), ochre: pair(p.gorse) },
};

const shade = (light: string, dark: string) => ({ value: { base: light, _dark: dark } });

export const semanticTokens = {
	colors,
	gradients: {
		sett: token("linear-gradient(90deg, {colors.accent.solid}, {colors.accent.solid})"),
	},
	shadows: {
		xs: token("0 0 #0000"),
		sm: token("0 0 #0000"),
		md: shade("0 8px 24px rgb(20 32 38 / 0.14)", "0 8px 24px rgb(0 0 0 / 0.5)"),
		lg: token("{shadows.md}"),
		overlay: token("{shadows.md}"),
		dialog: shade("0 24px 64px rgb(20 32 38 / 0.28)", "0 24px 64px rgb(0 0 0 / 0.7)"),
	},
};
