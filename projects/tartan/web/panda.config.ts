/**
 * Sett, the Tartan web interface's design system: warm stone neutrals, a loden accent, the
 * madder, ochre, woad and heather of a tartan's dyes for status, and a small set of recipes.
 * Every semantic colour is published as a CSS custom property (`--colors-fg-default`,
 * `--colors-accent-solid`, …); the names are the theming contract for extension-rendered UI
 * (see README.md), so rename them only with a migration.
 */
import { defineConfig, defineRecipe, defineSlotRecipe, defineUtility } from "@pandacss/dev";
import presetBase from "@pandacss/preset-base";
import presetPanda from "@pandacss/preset-panda";
import { RECIPES, SLOT_RECIPES } from "./design/recipes.ts";

// ---------------------------------------------------------------------------------------------
// Scales

/** The type scale: 11/12/14 (base)/15/17/21/26 px, each with its line height. Nothing below 11. */
const TYPE = {
	xs: ["11px", "16px"],
	sm: ["12px", "16px"],
	md: ["14px", "20px"],
	lg: ["15px", "22px"],
	xl: ["17px", "24px"],
	"2xl": ["21px", "28px"],
	"3xl": ["26px", "32px"],
} as const;

/**
 * Panda's own preset, with Sett's type scale and motion in place of its own, so a size below
 * 11px (the old `2xs`) or an off-scale duration is not a token at all.
 */
const presetPandaSett = {
	...presetPanda,
	theme: {
		...presetPanda.theme,
		tokens: {
			...presetPanda.theme?.tokens,
			fontSizes: Object.fromEntries(Object.entries(TYPE).map(([k, [size]]) => [k, { value: size }])),
			durations: {
				fast: { value: "100ms", description: "Hovers, presses, small state changes" },
				normal: { value: "160ms", description: "Things that move or open" },
				slow: { value: "240ms", description: "Sheets and dialogs entering" },
			},
			easings: {
				default: { value: "cubic-bezier(0.2, 0, 0, 1)" },
				out: { value: "cubic-bezier(0.16, 1, 0.3, 1)", description: "Entering: fast start, soft landing" },
				in: { value: "cubic-bezier(0.4, 0, 1, 1)", description: "Leaving" },
			},
		},
	},
};

/**
 * Font sizes carry their line height, so text on the scale always sits on the 4px grid. An
 * explicit `lineHeight` (prose's `relaxed`) set with it in one style still wins.
 */
const fontSize = defineUtility({
	className: "fs",
	values: "fontSizes",
	transform(value, { raw }) {
		const leading = TYPE[raw as keyof typeof TYPE]?.[1];
		return leading ? { fontSize: value, lineHeight: leading } : { fontSize: value };
	},
});

/**
 * The focus ring: a 2px loden outline shown for keyboard focus only. `outside` sits off the
 * element, `inside` within it (rows, tabs, scrolled lists), `within` on a container whose
 * control has focus.
 */
const focusRing = defineUtility({
	className: "focus-ring",
	values: ["outside", "inside", "within"],
	transform(value: string) {
		const ring = { outline: "2px solid var(--colors-focus)", outlineOffset: value === "inside" ? "-2px" : "2px" };
		if (value === "within") return { "&:has(:focus-visible)": ring };
		return { outline: "none", "&:focus-visible": ring };
	},
});

// ---------------------------------------------------------------------------------------------
// Label hues: eight categorical dyes, each a subtle ground, a readable text colour, a border
// and a solid swatch, in both themes. Text on ground is at least 4.5:1 in both.

const HUES = {
	loden: { solid: ["#1F6B4F", "#4FB38A"], fg: ["#1A5A43", "#7FD1AE"], bg: ["#E7F2EC", "rgb(79 179 138 / 0.16)"], rgb: "31 107 79", drgb: "79 179 138" },
	madder: { solid: ["#B4362C", "#F08A7E"], fg: ["#9A2E25", "#F08A7E"], bg: ["#FBEAE7", "rgb(240 138 126 / 0.16)"], rgb: "180 54 44", drgb: "240 138 126" },
	ochre: { solid: ["#A86A0C", "#E9B754"], fg: ["#7F520A", "#E9B754"], bg: ["#FBF0DA", "rgb(233 183 84 / 0.16)"], rgb: "168 106 12", drgb: "233 183 84" },
	woad: { solid: ["#2F5E8C", "#8AB4E0"], fg: ["#2F5E8C", "#8AB4E0"], bg: ["#E8EFF7", "rgb(138 180 224 / 0.16)"], rgb: "47 94 140", drgb: "138 180 224" },
	heather: { solid: ["#6B4F8A", "#B9A3D6"], fg: ["#6B4F8A", "#B9A3D6"], bg: ["#F0EBF6", "rgb(185 163 214 / 0.16)"], rgb: "107 79 138", drgb: "185 163 214" },
	moss: { solid: ["#5B7A2E", "#A9C77A"], fg: ["#4A6425", "#A9C77A"], bg: ["#EEF3E3", "rgb(169 199 122 / 0.16)"], rgb: "91 122 46", drgb: "169 199 122" },
	rust: { solid: ["#A4542A", "#E59A72"], fg: ["#8E4723", "#E59A72"], bg: ["#F8EBE3", "rgb(229 154 114 / 0.16)"], rgb: "164 84 42", drgb: "229 154 114" },
	slate: { solid: ["#4E5D6C", "#A9B7C5"], fg: ["#4E5D6C", "#A9B7C5"], bg: ["#ECEFF2", "rgb(169 183 197 / 0.16)"], rgb: "78 93 108", drgb: "169 183 197" },
} as const;

const LABEL_HUES = Object.keys(HUES) as (keyof typeof HUES)[];

const pair = ([base, dark]: readonly [string, string]) => ({ value: { base, _dark: dark } });

const labelTokens = Object.fromEntries(
	Object.entries(HUES).map(([name, h]) => [
		name,
		{
			solid: pair(h.solid),
			fg: pair(h.fg),
			bg: pair(h.bg),
			border: { value: { base: `rgb(${h.rgb} / 0.28)`, _dark: `rgb(${h.drgb} / 0.34)` } },
		},
	]),
);

// ---------------------------------------------------------------------------------------------
// Recipes

const transition = (property: string) => ({
	transitionProperty: property,
	transitionDuration: "fast",
	transitionTimingFunction: "default",
});

/** Buttons: one solid call to action per view, outline and ghost for the rest. */
const button = defineRecipe({
	className: "button",
	description: "Clickable actions",
	base: {
		display: "inline-flex",
		alignItems: "center",
		justifyContent: "center",
		gap: "1.5",
		fontWeight: "medium",
		borderRadius: "md",
		borderWidth: "1px",
		borderColor: "transparent",
		cursor: "pointer",
		whiteSpace: "nowrap",
		userSelect: "none",
		...transition("background-color, border-color, color, box-shadow"),
		focusRing: "outside",
		_disabled: { opacity: 0.55, cursor: "not-allowed" },
	},
	variants: {
		variant: {
			solid: {
				bg: "accent.solid",
				color: "accent.contrast",
				boxShadow: "xs",
				_hover: { bg: "accent.emphasis" },
			},
			outline: {
				bg: "bg.surface",
				borderColor: "border.default",
				color: "fg.default",
				boxShadow: "xs",
				_hover: { bg: "bg.subtle", borderColor: "border.strong" },
			},
			ghost: {
				bg: "transparent",
				color: "fg.muted",
				_hover: { bg: "bg.subtle", color: "fg.default" },
			},
			danger: {
				bg: "bg.surface",
				borderColor: "danger.border",
				color: "danger.fg",
				_hover: { bg: "danger.subtle" },
			},
			dangerSolid: {
				bg: "danger.solid",
				color: "danger.contrast",
				boxShadow: "xs",
				_hover: { bg: "danger.emphasis" },
			},
			subtle: {
				bg: "bg.subtle",
				color: "fg.default",
				_hover: { bg: "bg.muted" },
			},
			link: {
				h: "auto",
				px: "0",
				bg: "transparent",
				color: "accent.fg",
				textDecoration: "underline",
				textDecorationColor: "accent.border",
				textUnderlineOffset: "3px",
				_hover: { textDecorationColor: "currentColor" },
			},
		},
		size: {
			xs: { h: "6", px: "2", fontSize: "sm", gap: "1" },
			sm: { h: "8", px: "3", fontSize: "md" },
			md: { h: "9", px: "3.5", fontSize: "md" },
			lg: { h: "10", px: "4", fontSize: "lg", gap: "2" },
		},
		/** Square, for a button that shows only an icon (it still needs an accessible label). */
		iconOnly: { true: { px: "0", aspectRatio: "1" } },
		full: { true: { w: "full" } },
	},
	defaultVariants: { variant: "outline", size: "md" },
});

/**
 * Text inputs, selects and text areas. Invalid shows only once the person has touched the
 * field (`:user-invalid`) or the form says so (`aria-invalid`), never for an empty required
 * field on load.
 */
const field = defineRecipe({
	className: "field",
	description: "Form controls",
	base: {
		width: "100%",
		bg: "bg.surface",
		color: "fg.default",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		px: "3",
		fontSize: "md",
		...transition("border-color, box-shadow"),
		_placeholder: { color: "fg.subtle" },
		_hover: { borderColor: "border.strong" },
		_focusVisible: {
			outline: "none",
			borderColor: "accent.solid",
			boxShadow: "0 0 0 3px token(colors.accent.ring)",
		},
		"&[aria-invalid=true], &:user-invalid": { borderColor: "danger.solid" },
		_disabled: { opacity: 0.6, cursor: "not-allowed" },
		// A native select drawn like the other fields, with its own chevron.
		"&:is(select)": {
			appearance: "none",
			pr: "8",
			cursor: "pointer",
			backgroundImage:
				"url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='16' height='16' viewBox='0 0 24 24' fill='none' stroke='%23948A7F' stroke-width='2' stroke-linecap='round' stroke-linejoin='round'%3E%3Cpath d='M8 9l4-4 4 4M8 15l4 4 4-4'/%3E%3C/svg%3E\")",
			backgroundRepeat: "no-repeat",
			backgroundPosition: "right 0.6rem center",
		},
	},
	variants: {
		multiline: {
			true: { py: "2", minH: "24", resize: "vertical", lineHeight: "relaxed" },
			false: { h: "9" },
		},
		size: {
			sm: { h: "8", fontSize: "md" },
			md: {},
		},
		mono: { true: { fontFamily: "mono", fontSize: "sm" } },
	},
	defaultVariants: { multiline: false, size: "md" },
});

/**
 * Small labels for kinds, counts and statuses, matching the SDK's tartan-ui tones (neutral,
 * info, success, warning, danger, muted), plus accent. Square-ish: only state badges and
 * avatars are round.
 */
const badge = defineRecipe({
	className: "badge",
	description: "Status and metadata labels",
	base: {
		display: "inline-flex",
		alignItems: "center",
		gap: "1",
		borderRadius: "sm",
		px: "1.5",
		h: "5",
		fontSize: "xs",
		fontWeight: "medium",
		whiteSpace: "nowrap",
		borderWidth: "1px",
		fontVariantNumeric: "tabular-nums",
	},
	variants: {
		tone: {
			neutral: { bg: "bg.subtle", color: "fg.muted", borderColor: "border.default" },
			muted: { bg: "transparent", color: "fg.subtle", borderColor: "border.default" },
			accent: { bg: "accent.subtle", color: "accent.fg", borderColor: "accent.border" },
			info: { bg: "info.subtle", color: "info.fg", borderColor: "info.border" },
			success: { bg: "success.subtle", color: "success.fg", borderColor: "success.border" },
			danger: { bg: "danger.subtle", color: "danger.fg", borderColor: "danger.border" },
			warning: { bg: "warning.subtle", color: "warning.fg", borderColor: "warning.border" },
		},
	},
	defaultVariants: { tone: "neutral" },
});

const hueVariants = Object.fromEntries(
	LABEL_HUES.map((hue) => [
		hue,
		{ bg: `label.${hue}.bg`, color: `label.${hue}.fg`, borderColor: `label.${hue}.border` },
	]),
);

/**
 * Chips: a property's option or value, a filter or a toggle. A hue colours an option;
 * `interactive` chips are buttons or links that can be pressed (`aria-pressed`) or current
 * (`aria-current`).
 */
const chip = defineRecipe({
	className: "chip",
	description: "Labels, options and toggles",
	base: {
		display: "inline-flex",
		alignItems: "center",
		gap: "1",
		maxW: "full",
		h: "5",
		px: "1.5",
		borderRadius: "sm",
		borderWidth: "1px",
		fontSize: "xs",
		fontWeight: "medium",
		whiteSpace: "nowrap",
		overflow: "hidden",
		textOverflow: "ellipsis",
	},
	variants: {
		hue: {
			neutral: { bg: "bg.subtle", color: "fg.muted", borderColor: "border.default" },
			...hueVariants,
		},
		size: {
			sm: {},
			md: { h: "7", px: "2.5", fontSize: "sm", gap: "1.5" },
		},
		interactive: {
			true: {
				cursor: "pointer",
				bg: "bg.surface",
				color: "fg.muted",
				borderColor: "border.default",
				...transition("background-color, border-color, color"),
				focusRing: "outside",
				_hover: { borderColor: "border.strong", color: "fg.default" },
				"&[aria-pressed=true], &[aria-current=page]": {
					bg: "accent.subtle",
					borderColor: "accent.border",
					color: "accent.fg",
				},
			},
		},
	},
	defaultVariants: { hue: "neutral", size: "sm" },
});

/** Tabs: a line under a row of tabs; the current one carries the sett stripe. */
const tabs = defineSlotRecipe({
	className: "tabs",
	description: "Tabbed navigation and tab lists",
	slots: ["list", "tab"],
	base: {
		list: {
			display: "flex",
			alignItems: "flex-end",
			gap: "1",
			boxShadow: "inset 0 -1px 0 token(colors.border.default)",
			overflowX: "auto",
			overflowY: "hidden",
			scrollbarWidth: "none",
		},
		tab: {
			position: "relative",
			display: "inline-flex",
			alignItems: "center",
			gap: "2",
			px: "3",
			color: "fg.muted",
			fontWeight: "medium",
			whiteSpace: "nowrap",
			cursor: "pointer",
			borderTopRadius: "md",
			...transition("color, background-color"),
			focusRing: "inside",
			_hover: { color: "fg.default", bg: "bg.subtle" },
			"&::after": {
				content: '""',
				position: "absolute",
				insetX: "0",
				bottom: "0",
				h: "2px",
				bg: "transparent",
			},
			"&[aria-current=page], &[aria-selected=true]": {
				color: "fg.default",
				_after: { backgroundImage: "token(gradients.sett)" },
				_hover: { bg: "transparent" },
			},
		},
	},
	variants: {
		size: {
			sm: { tab: { h: "8", fontSize: "sm" }, list: { px: "1.5" } },
			md: { tab: { h: "10", fontSize: "md" } },
		},
	},
	defaultVariants: { size: "md" },
});

/** A segmented control: a few mutually exclusive options, such as a filter. */
const segmented = defineSlotRecipe({
	className: "segmented",
	description: "Segmented controls",
	slots: ["root", "item", "count"],
	base: {
		root: {
			display: "inline-flex",
			p: "0.5",
			gap: "0.5",
			bg: "bg.subtle",
			borderRadius: "md",
			borderWidth: "1px",
			borderColor: "border.default",
		},
		item: {
			display: "inline-flex",
			alignItems: "center",
			gap: "1.5",
			h: "7",
			px: "2.5",
			fontSize: "md",
			fontWeight: "medium",
			borderRadius: "sm",
			color: "fg.muted",
			cursor: "pointer",
			...transition("background-color, color, box-shadow"),
			focusRing: "outside",
			_hover: { color: "fg.default" },
			"&[aria-pressed=true], &[aria-checked=true]": {
				bg: "bg.surface",
				color: "fg.default",
				boxShadow: "0 0 0 1px token(colors.border.default)",
			},
		},
		count: { fontSize: "sm", color: "fg.subtle", fontVariantNumeric: "tabular-nums" },
	},
});

/** An on/off switch: a `button` with `role="switch"` and `aria-checked`. */
const switchControl = defineRecipe({
	className: "switch-control",
	description: "On/off switches",
	base: {
		position: "relative",
		display: "inline-block",
		w: "8",
		h: "5",
		flexShrink: 0,
		borderRadius: "full",
		bg: "bg.muted",
		borderWidth: "1px",
		borderColor: "border.strong",
		cursor: "pointer",
		...transition("background-color, border-color"),
		focusRing: "outside",
		"&[aria-checked=true]": { bg: "accent.solid", borderColor: "accent.solid" },
		"&::after": {
			content: '""',
			position: "absolute",
			top: "1px",
			left: "1px",
			w: "4",
			h: "4",
			borderRadius: "full",
			bg: "bg.surface",
			boxShadow: "xs",
			transitionProperty: "transform",
			transitionDuration: "normal",
			transitionTimingFunction: "default",
		},
		"&[aria-checked=true]::after": { transform: "translateX(12px)", bg: "accent.contrast" },
	},
});

/** A key on the keyboard, in shortcut hints. */
const kbd = defineRecipe({
	className: "kbd",
	description: "Keyboard keys",
	base: {
		display: "inline-grid",
		placeItems: "center",
		minW: "5",
		h: "5",
		px: "1",
		fontFamily: "body",
		fontSize: "xs",
		fontWeight: "medium",
		color: "fg.muted",
		bg: "bg.surface",
		borderWidth: "1px",
		borderBottomWidth: "2px",
		borderColor: "border.default",
		borderRadius: "sm",
	},
});

/** An initial or picture for a person or org. */
const avatar = defineRecipe({
	className: "avatar",
	description: "People and orgs",
	base: {
		display: "inline-grid",
		placeItems: "center",
		flexShrink: 0,
		overflow: "hidden",
		fontWeight: "semibold",
		textTransform: "uppercase",
		bg: "accent.subtle",
		color: "accent.fg",
		borderWidth: "1px",
		borderColor: "accent.border",
	},
	variants: {
		shape: { circle: { borderRadius: "full" }, square: { borderRadius: "md" } },
		size: {
			xs: { w: "5", h: "5", fontSize: "xs", borderWidth: "0" },
			sm: { w: "6", h: "6", fontSize: "xs" },
			md: { w: "8", h: "8", fontSize: "sm" },
			lg: { w: "10", h: "10", fontSize: "lg" },
			xl: { w: "16", h: "16", fontSize: "2xl" },
		},
		hue: Object.fromEntries(
			LABEL_HUES.map((hue) => [hue, { bg: `label.${hue}.bg`, color: `label.${hue}.fg`, borderColor: `label.${hue}.border` }]),
		),
	},
	defaultVariants: { shape: "circle", size: "md" },
});

/** The number of a step in a short how-to. */
const stepNumber = defineRecipe({
	className: "step-number",
	description: "Numbered steps",
	base: {
		display: "inline-grid",
		placeItems: "center",
		w: "5",
		h: "5",
		flexShrink: 0,
		borderRadius: "sm",
		bg: "accent.subtle",
		color: "accent.fg",
		fontSize: "xs",
		fontWeight: "semibold",
		fontVariantNumeric: "tabular-nums",
	},
});

/** Bordered surfaces with an optional header and body. */
const card = defineSlotRecipe({
	className: "card",
	description: "Surfaces",
	slots: ["root", "header", "title", "body"],
	base: {
		root: {
			bg: "bg.surface",
			borderWidth: "1px",
			borderColor: "border.default",
			borderRadius: "xl",
			boxShadow: "xs",
			overflow: "hidden",
		},
		header: {
			display: "flex",
			alignItems: "center",
			justifyContent: "space-between",
			gap: "3",
			px: "5",
			minH: "12",
			py: "2.5",
			borderBottomWidth: "1px",
			borderColor: "border.subtle",
			bg: "bg.surface",
		},
		title: { display: "inline-flex", alignItems: "center", gap: "2", fontSize: "md", fontWeight: "semibold", color: "fg.default", letterSpacing: "-0.005em" },
		body: { p: "5" },
	},
});

// ---------------------------------------------------------------------------------------------

export default defineConfig({
	presets: [presetBase, presetPandaSett],
	preflight: true,
	include: ["./src/**/*.{ts,vue,astro}"],
	exclude: ["./src/**/*.test.ts", "./src/lib/sandbox/ext/**"],
	outdir: "styled-system",
	jsxFramework: "vue",
	jsxStyleProps: "none",
	strictTokens: false,
	conditions: {
		extend: {
			dark: "[data-theme=dark] &",
			light: "[data-theme=light] &",
		},
	},
	utilities: { extend: { fontSize, focusRing } },
	globalCss: {
		"html, body": {
			bg: "bg.canvas",
			color: "fg.default",
			fontFamily: "body",
			fontSize: "md",
			fontFeatureSettings: "'cv11', 'ss01'",
			WebkitFontSmoothing: "antialiased",
			colorScheme: "light",
			_dark: { colorScheme: "dark" },
		},
		"::selection": { bg: "accent.subtle" },
		// The theme setting decides light or dark, also inside Pierre's trees and diffs, whose
		// shadow roots otherwise follow the system's preference.
		"html[data-theme=dark], [data-theme=dark] file-tree-container, [data-theme=dark] diffs-container": {
			colorScheme: "dark",
		},
		"html[data-theme=light], [data-theme=light] file-tree-container, [data-theme=light] diffs-container": {
			colorScheme: "light",
		},
		"code, kbd, pre, samp": { fontFamily: "mono", fontFeatureSettings: "normal" },
		// Native checkboxes, radios and ranges in the accent, for any not yet on the components.
		"input[type=checkbox], input[type=radio], input[type=range], progress": { accentColor: "var(--colors-accent-solid)" },
		"input[type=checkbox], input[type=radio]": { w: "4", h: "4", cursor: "pointer" },
		"h1, h2, h3": { textWrap: "balance" },
		"::-webkit-scrollbar": { w: "10px", h: "10px" },
		"::-webkit-scrollbar-thumb": { bg: "border.strong", borderRadius: "full", border: "3px solid transparent", backgroundClip: "content-box" },
		// Numbers that line up: times, counts and anything marked numeric.
		"time, [data-numeric], td": { fontVariantNumeric: "tabular-nums" },
		".sr-only": { srOnly: true },
		// DataTable columns that give way on narrow screens.
		"@media (max-width: 639.98px)": { ".hide-below-sm": { display: "none" } },
		"@media (max-width: 767.98px)": { ".hide-below-md": { display: "none" } },
		"@media (max-width: 1023.98px)": { ".hide-below-lg": { display: "none" } },
		"@media (prefers-reduced-motion: reduce)": {
			"*, *::before, *::after": {
				animationDuration: "0.01ms !important",
				animationIterationCount: "1 !important",
				transitionDuration: "0.01ms !important",
				scrollBehavior: "auto !important",
			},
		},
	},
	theme: {
		extend: {
			keyframes: {
				fadeIn: { from: { opacity: 0 }, to: { opacity: 1 } },
				fadeOut: { from: { opacity: 1 }, to: { opacity: 0 } },
				popIn: { from: { opacity: 0, transform: "scale(0.96)" }, to: { opacity: 1, transform: "scale(1)" } },
				popOut: { from: { opacity: 1, transform: "scale(1)" }, to: { opacity: 0, transform: "scale(0.96)" } },
				dialogIn: { from: { opacity: 0, transform: "translateY(8px) scale(0.98)" }, to: { opacity: 1, transform: "none" } },
				sheetIn: { from: { transform: "translateX(100%)" }, to: { transform: "none" } },
				sheetUp: { from: { transform: "translateY(100%)" }, to: { transform: "none" } },
				toastIn: { from: { opacity: 0, transform: "translateY(12px)" }, to: { opacity: 1, transform: "none" } },
				shimmer: { from: { backgroundPosition: "200% 0" }, to: { backgroundPosition: "-200% 0" } },
			},
			tokens: {
				fonts: {
					body: {
						value:
							"'Inter Variable', Inter, ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif",
					},
					mono: {
						value:
							"'JetBrains Mono Variable', ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
					},
				},
				gradients: {
					// The sett stripe: loden, madder and ochre in a tartan's uneven count.
					sett: {
						value:
							"linear-gradient(90deg, {colors.dye.loden} 0 46%, {colors.dye.madder} 46% 54%, {colors.dye.loden} 54% 88%, {colors.dye.ochre} 88% 92%, {colors.dye.loden} 92% 100%)",
					},
				},
				// Square-cut, like a woven block: small radii throughout, round only for people.
				radii: {
					xs: { value: "2px" },
					sm: { value: "3px" },
					md: { value: "4px" },
					lg: { value: "6px" },
					xl: { value: "8px" },
					full: { value: "9999px" },
				},
				/** Stacking layers, lowest first. Nothing else sets a z-index above `sticky`. */
				zIndex: {
					base: { value: 0 },
					raised: { value: 1 },
					sticky: { value: 20 },
					header: { value: 30 },
					overlay: { value: 50 },
					modal: { value: 60 },
					popover: { value: 70 },
					toast: { value: 80 },
					tooltip: { value: 90 },
				},
				animations: {
					fadeIn: { value: "fadeIn {durations.fast} {easings.out}" },
					fadeOut: { value: "fadeOut {durations.fast} {easings.in}" },
					popIn: { value: "popIn {durations.fast} {easings.out}" },
					popOut: { value: "popOut {durations.fast} {easings.in}" },
					dialogIn: { value: "dialogIn {durations.normal} {easings.out}" },
					sheetIn: { value: "sheetIn {durations.slow} {easings.out}" },
					sheetUp: { value: "sheetUp {durations.slow} {easings.out}" },
					toastIn: { value: "toastIn {durations.normal} {easings.out}" },
					shimmer: { value: "shimmer 1.6s linear infinite" },
				},
				colors: {
					// The dyes of the mark and the stripe.
					dye: {
						loden: { value: "#1F6B4F" },
						lodenDeep: { value: "#14473A" },
						madder: { value: "#B4362C" },
						ochre: { value: "#D9A441" },
					},
				},
			},
			semanticTokens: {
				colors: {
					bg: {
						canvas: { value: { base: "#FBFAF8", _dark: "#131211" } },
						surface: { value: { base: "#FFFFFF", _dark: "#1A1816" } },
						subtle: { value: { base: "#F4F1EC", _dark: "#22201D" } },
						muted: { value: { base: "#E8E2D9", _dark: "#332E2A" } },
						// Board lanes sit below cards; cards are raised above them in both themes.
						lane: { value: { base: "#F3EFE9", _dark: "#1B1816" } },
						raised: { value: { base: "#FFFFFF", _dark: "#24201D" } },
						// The app's sidebar, a step below the canvas.
						sidebar: { value: { base: "#F5F2ED", _dark: "#171514" } },
						// A row or item under the pointer, and the current one.
						hover: { value: { base: "rgb(60 45 30 / 0.05)", _dark: "rgb(255 245 230 / 0.05)" } },
						active: { value: { base: "rgb(60 45 30 / 0.08)", _dark: "rgb(255 245 230 / 0.08)" } },
						// Behind a dialog or sheet.
						scrim: { value: { base: "rgb(31 27 23 / 0.32)", _dark: "rgb(0 0 0 / 0.6)" } },
					},
					fg: {
						default: { value: { base: "#1F1B17", _dark: "#F2EDE6" } },
						muted: { value: { base: "#5E564D", _dark: "#B5ABA0" } },
						// #766D63 was 4.43:1 on bg.subtle; #726960 is at least 4.7:1 on canvas, surface
						// and subtle.
						subtle: { value: { base: "#726960", _dark: "#948A7F" } },
					},
					border: {
						default: { value: { base: "#E9E4DC", _dark: "#2B2724" } },
						// Dividers between rows inside a surface: quieter than a surface's edge.
						subtle: { value: { base: "#F0ECE6", _dark: "#24211E" } },
						strong: { value: { base: "#D6CEC3", _dark: "#433C36" } },
					},
					focus: { value: { base: "#1F6B4F", _dark: "#4FB38A" } },
					accent: {
						solid: { value: { base: "#1F6B4F", _dark: "#4FB38A" } },
						emphasis: { value: { base: "#17543E", _dark: "#6CC49F" } },
						// Text on accent.solid: white on loden (6.4:1), dark stone on light loden (7.1:1).
						contrast: { value: { base: "#FFFFFF", _dark: "#161412" } },
						fg: { value: { base: "#1A5A43", _dark: "#7FD1AE" } },
						subtle: { value: { base: "#E7F2EC", _dark: "rgb(79 179 138 / 0.14)" } },
						border: { value: { base: "rgb(31 107 79 / 0.28)", _dark: "rgb(79 179 138 / 0.34)" } },
						ring: { value: { base: "rgb(31 107 79 / 0.28)", _dark: "rgb(79 179 138 / 0.32)" } },
					},
					success: {
						solid: { value: { base: "#2F7D4A", _dark: "#6FC08A" } },
						// #2F7D4A is 4.41:1 on bg.subtle; text uses a deeper green.
						fg: { value: { base: "#2B7444", _dark: "#6FC08A" } },
						subtle: { value: { base: "#E6F2EA", _dark: "rgb(111 192 138 / 0.14)" } },
						border: { value: { base: "rgb(47 125 74 / 0.3)", _dark: "rgb(111 192 138 / 0.34)" } },
					},
					danger: {
						solid: { value: { base: "#B4362C", _dark: "#F08A7E" } },
						fg: { value: { base: "#B4362C", _dark: "#F08A7E" } },
						emphasis: { value: { base: "#962C24", _dark: "#F4A398" } },
						// Text on danger.solid: white on madder (5.9:1), dark stone on light madder.
						contrast: { value: { base: "#FFFFFF", _dark: "#161412" } },
						subtle: { value: { base: "#FBEAE7", _dark: "rgb(240 138 126 / 0.14)" } },
						border: { value: { base: "rgb(180 54 44 / 0.35)", _dark: "rgb(240 138 126 / 0.4)" } },
					},
					warning: {
						solid: { value: { base: "#A86A0C", _dark: "#E9B754" } },
						// #A86A0C is 4.19:1 on canvas; text uses a deeper ochre (5.0:1 or better).
						fg: { value: { base: "#8F5B0A", _dark: "#E9B754" } },
						subtle: { value: { base: "#FBF0DA", _dark: "rgb(233 183 84 / 0.14)" } },
						border: { value: { base: "rgb(168 106 12 / 0.35)", _dark: "rgb(233 183 84 / 0.38)" } },
					},
					info: {
						solid: { value: { base: "#2F5E8C", _dark: "#8AB4E0" } },
						fg: { value: { base: "#2F5E8C", _dark: "#8AB4E0" } },
						subtle: { value: { base: "#E8EFF7", _dark: "rgb(138 180 224 / 0.14)" } },
						border: { value: { base: "rgb(47 94 140 / 0.3)", _dark: "rgb(138 180 224 / 0.34)" } },
					},
					closed: {
						DEFAULT: { value: { base: "#6B4F8A", _dark: "#B9A3D6" } },
						fg: { value: { base: "#6B4F8A", _dark: "#B9A3D6" } },
						subtle: { value: { base: "#F0EBF6", _dark: "rgb(185 163 214 / 0.14)" } },
					},
					label: labelTokens,
					sett: {
						// The mark's colours, which keep their dyes in both themes.
						ground: { value: { base: "{colors.dye.loden}", _dark: "{colors.dye.lodenDeep}" } },
						madder: { value: "{colors.dye.madder}" },
						ochre: { value: "{colors.dye.ochre}" },
					},
				},
				shadows: {
					xs: { value: { base: "0 1px 0 rgb(31 27 23 / 0.04)", _dark: "0 1px 0 rgb(0 0 0 / 0.3)" } },
					sm: { value: { base: "0 1px 2px rgb(31 27 23 / 0.06)", _dark: "0 1px 2px rgb(0 0 0 / 0.4)" } },
					md: {
						value: {
							base: "0 8px 24px -6px rgb(60 40 20 / 0.16), 0 2px 6px -2px rgb(60 40 20 / 0.1)",
							_dark: "0 8px 24px -6px rgb(0 0 0 / 0.55), 0 2px 6px -2px rgb(0 0 0 / 0.4)",
						},
					},
					lg: { value: "{shadows.md}" },
					// Menus, popovers and toasts float above the page.
					overlay: {
						value: {
							base: "0 12px 32px -8px rgb(60 40 20 / 0.2), 0 2px 6px -2px rgb(60 40 20 / 0.12)",
							_dark: "0 12px 32px -8px rgb(0 0 0 / 0.7), 0 0 0 1px rgb(255 255 255 / 0.04)",
						},
					},
					dialog: {
						value: {
							base: "0 24px 64px -12px rgb(60 40 20 / 0.32)",
							_dark: "0 24px 64px -12px rgb(0 0 0 / 0.8), 0 0 0 1px rgb(255 255 255 / 0.05)",
						},
					},
				},
			},
			recipes: { button, field, badge, chip, switchControl, kbd, avatar, stepNumber, ...RECIPES },
			slotRecipes: { card, tabs, segmented, ...SLOT_RECIPES },
		},
	},
	staticCss: {
		recipes: {
			button: ["*"],
			field: ["*"],
			badge: ["*"],
			chip: ["*"],
			card: ["*"],
			avatar: ["*"],
			menu: ["*"],
			popover: ["*"],
			tooltip: ["*"],
			dialog: ["*"],
			formField: ["*"],
			listbox: ["*"],
			check: ["*"],
			table: ["*"],
			toast: ["*"],
			alert: ["*"],
			spinner: ["*"],
			tabs: ["*"],
		},
	},
});
