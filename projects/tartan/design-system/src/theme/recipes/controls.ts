import { defineRecipe, defineSlotRecipe } from "@pandacss/dev";
import { LABEL_HUES } from "../palette.ts";
import { transition } from "./shared.ts";

/** Buttons: one `solid` in a view, `outline` for the rest. */
export const button = defineRecipe({
	className: "button",
	description: "Clickable actions",
	base: {
		display: "inline-flex",
		alignItems: "center",
		justifyContent: "center",
		flexShrink: 0,
		gap: "2",
		fontFamily: "body",
		fontWeight: "medium",
		borderRadius: "md",
		borderWidth: "1px",
		borderColor: "transparent",
		cursor: "pointer",
		whiteSpace: "nowrap",
		userSelect: "none",
		textDecoration: "none",
		...transition("background-color, border-color, color"),
		focusRing: "outside",
		"&:disabled, &[aria-disabled=true]": { opacity: 0.55, cursor: "not-allowed" },
	},
	variants: {
		variant: {
			solid: { bg: "accent.solid", color: "accent.contrast", fontWeight: "semibold", _hover: { bg: "accent.emphasis" } },
			outline: { bg: "bg.surface", borderColor: "border.default", color: "fg.default", _hover: { borderColor: "border.strong" } },
			ghost: { bg: "transparent", color: "fg.default", _hover: { bg: "bg.hover" }, "&[data-pressed], &[data-state=open]": { bg: "bg.active" } },
			subtle: { bg: "bg.muted", color: "fg.default", _hover: { bg: "bg.active" } },
			danger: { bg: "bg.surface", borderColor: "danger.border", color: "danger.fg", _hover: { bg: "danger.subtle" } },
			dangerSolid: { bg: "danger.solid", color: "danger.contrast", fontWeight: "semibold", _hover: { bg: "danger.emphasis" } },
			link: {
				h: "auto",
				px: "0",
				bg: "transparent",
				color: "accent.fg",
				fontWeight: "normal",
				_hover: { textDecoration: "underline", textUnderlineOffset: "3px" },
			},
		},
		size: {
			xs: { h: "6", px: "2", fontSize: "xs", gap: "1" },
			sm: { h: "8", px: "2.5", fontSize: "sm", gap: "1.5" },
			md: { h: "9", px: "3", fontSize: "control" },
			lg: { h: "12", px: "5", fontSize: "lg" },
		},
		iconOnly: { true: { px: "0", aspectRatio: "1" } },
		full: { true: { w: "full" } },
	},
	compoundVariants: [
		{ variant: "solid", size: "md", css: { px: "4" } },
		{ variant: "link", size: ["xs", "sm", "md", "lg"], css: { h: "auto", px: "0" } },
	],
	defaultVariants: { variant: "outline", size: "md" },
});

/**
 * Text fields. Invalid shows once the person has touched the field or the form says so,
 * never on an empty required field as the page loads.
 */
export const field = defineRecipe({
	className: "field",
	description: "Form controls",
	base: {
		w: "full",
		minW: "0",
		fontFamily: "body",
		bg: "bg.surface",
		color: "fg.default",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		px: "3",
		fontSize: "control",
		...transition("border-color"),
		_placeholder: { color: "fg.muted", opacity: 1 },
		_hover: { borderColor: "border.strong" },
		focusRing: "outside",
		"&[aria-invalid=true], &:user-invalid": { borderColor: "danger.solid" },
		_disabled: { opacity: 0.6, cursor: "not-allowed" },
	},
	variants: {
		multiline: { true: { display: "block", py: "2", minH: "20", resize: "vertical" }, false: { h: "9" } },
		size: { sm: { h: "8", fontSize: "sm", px: "2.5" }, md: {} },
		mono: { true: { fontFamily: "mono", fontSize: "code" } },
	},
	defaultVariants: { multiline: false, size: "md" },
});

const tone = (name: string) => ({ bg: `${name}.subtle`, color: `${name}.fg`, borderColor: "transparent" });

/** A short word about something: its kind, a count, a state. */
export const badge = defineRecipe({
	className: "badge",
	description: "Status and metadata labels",
	base: {
		display: "inline-flex",
		alignItems: "center",
		gap: "1",
		borderRadius: "sm",
		borderWidth: "1px",
		px: "1.5",
		minH: "5",
		fontSize: "xs",
		fontWeight: "medium",
		whiteSpace: "nowrap",
		fontVariantNumeric: "tabular-nums",
	},
	variants: {
		tone: {
			neutral: { bg: "bg.muted", color: "fg.default", borderColor: "transparent" },
			muted: { bg: "transparent", color: "fg.muted", borderColor: "border.default" },
			accent: tone("accent"),
			info: tone("info"),
			success: tone("success"),
			danger: tone("danger"),
			warning: tone("warning"),
		},
	},
	defaultVariants: { tone: "neutral" },
});

const hueVariants = Object.fromEntries(
	LABEL_HUES.map((hue) => [hue, { bg: `label.${hue}.bg`, color: `label.${hue}.fg`, borderColor: "transparent" }]),
);

/** A label, an option's value, or (with `interactive`) a filter that can be pressed. */
export const chip = defineRecipe({
	className: "chip",
	description: "Labels, options and toggles",
	base: {
		display: "inline-flex",
		alignItems: "center",
		gap: "1",
		maxW: "full",
		minH: "5",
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
		hue: { neutral: { bg: "bg.muted", color: "fg.default", borderColor: "transparent" }, ...hueVariants },
		size: { sm: {}, md: { minH: "7", px: "2.5", fontSize: "sm", gap: "1.5" } },
		interactive: {
			true: {
				cursor: "pointer",
				bg: "bg.surface",
				color: "fg.default",
				borderColor: "border.default",
				...transition("background-color, border-color"),
				focusRing: "outside",
				_hover: { borderColor: "border.strong" },
				"&[aria-pressed=true], &[aria-current=page]": { bg: "bg.selected", borderColor: "transparent" },
			},
		},
	},
	defaultVariants: { hue: "neutral", size: "sm" },
});

/** A few exclusive choices in one control. */
export const segmented = defineSlotRecipe({
	className: "segmented",
	description: "Segmented controls",
	slots: ["root", "item", "count"],
	base: {
		root: { display: "inline-flex", justifySelf: "start", gap: "1", p: "0.5", bg: "bg.muted", borderRadius: "md" },
		item: {
			display: "inline-flex",
			alignItems: "center",
			justifyContent: "center",
			gap: "1.5",
			minH: "7",
			px: "2.5",
			fontSize: "sm",
			fontWeight: "medium",
			borderRadius: "sm",
			color: "fg.default",
			cursor: "pointer",
			...transition("background-color"),
			focusRing: "outside",
			_hover: { bg: "bg.hover" },
			"&[aria-pressed=true], &[aria-checked=true], &[aria-current=page], &[data-state=checked]": { bg: "bg.surface", fontWeight: "semibold" },
		},
		count: { color: "fg.muted", fontVariantNumeric: "tabular-nums" },
	},
});

/** An on or off switch. */
export const switchControl = defineRecipe({
	className: "switch-control",
	description: "On/off switches",
	base: {
		position: "relative",
		display: "inline-block",
		w: "9",
		h: "5",
		flexShrink: 0,
		borderRadius: "full",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.strong",
		cursor: "inherit",
		...transition("background-color, border-color"),
		focusRing: "outside",
		"&[data-focus-visible]": { outline: "2px solid token(colors.focus)", outlineOffset: "2px" },
		"&[aria-checked=true], &[data-state=checked]": { bg: "accent.solid", borderColor: "accent.solid" },
		_after: {
			content: '""',
			position: "absolute",
			top: "2px",
			left: "2px",
			w: "3.5",
			h: "3.5",
			borderRadius: "full",
			bg: "fg.muted",
			transitionProperty: "transform",
			transitionDuration: "normal",
			transitionTimingFunction: "default",
		},
		"&[aria-checked=true]::after, &[data-state=checked]::after": { transform: "translateX(1rem)", bg: "accent.contrast" },
	},
});

/** Checkboxes and radio buttons, with their label. */
export const check = defineSlotRecipe({
	className: "check",
	description: "Checkboxes and radio buttons",
	slots: ["root", "control", "indicator", "label", "description"],
	base: {
		root: {
			position: "relative",
			display: "inline-flex",
			alignItems: "flex-start",
			gap: "2.5",
			cursor: "pointer",
			"&[data-disabled]": { cursor: "not-allowed", opacity: 0.6 },
		},
		control: {
			display: "inline-grid",
			placeItems: "center",
			flexShrink: 0,
			w: "4.5",
			h: "4.5",
			mt: "3px",
			bg: "bg.surface",
			borderWidth: "1.5px",
			borderColor: "fg.muted",
			color: "accent.contrast",
			...transition("background-color, border-color"),
			"&[data-focus-visible]": { outline: "2px solid token(colors.focus)", outlineOffset: "2px" },
			"&[data-state=checked], &[data-state=indeterminate]": { bg: "accent.solid", borderColor: "accent.solid" },
			"&[data-invalid]": { borderColor: "danger.solid" },
		},
		indicator: { display: "grid", placeItems: "center", "&[hidden]": { display: "none" } },
		label: { display: "block", color: "fg.default" },
		description: { display: "block", fontSize: "sm", color: "fg.muted" },
	},
	variants: {
		shape: {
			box: { control: { borderRadius: "sm" } },
			circle: { control: { borderRadius: "full", "&[data-state=checked]": { bg: "bg.surface", borderWidth: "5px" } } },
		},
	},
	defaultVariants: { shape: "box" },
});

/** A key on the keyboard. */
export const kbd = defineRecipe({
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
		color: "fg.muted",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "sm",
	},
	variants: { tone: { default: {}, inverse: { color: "inherit", borderColor: "currentColor", opacity: 0.8 } } },
	defaultVariants: { tone: "default" },
});

/** A person, an org or a repository without a picture: initials on a quiet ground. */
export const avatar = defineRecipe({
	className: "avatar",
	description: "People and orgs",
	base: {
		display: "inline-grid",
		placeItems: "center",
		flexShrink: 0,
		overflow: "hidden",
		fontWeight: "bold",
		lineHeight: "1",
		bg: "fg.default",
		color: "bg.canvas",
	},
	variants: {
		shape: { circle: { borderRadius: "full" }, square: { borderRadius: "22%" } },
		size: {
			xs: { w: "5", h: "5", fontSize: "[0.5625rem]" },
			sm: { w: "6", h: "6", fontSize: "[0.625rem]" },
			md: { w: "7.5", h: "7.5", fontSize: "[0.8125rem]" },
			lg: { w: "10", h: "10", fontSize: "[1.0625rem]" },
			xl: { w: "15", h: "15", fontSize: "[1.625rem]" },
		},
		hue: Object.fromEntries(LABEL_HUES.map((hue) => [hue, { bg: `label.${hue}.bg`, color: `label.${hue}.fg` }])),
	},
	defaultVariants: { shape: "circle", size: "md" },
});

/** The number of a step in a short how-to. */
export const stepNumber = defineRecipe({
	className: "step-number",
	description: "Numbered steps",
	base: {
		display: "inline-grid",
		placeItems: "center",
		w: "6",
		h: "6",
		flexShrink: 0,
		borderRadius: "full",
		bg: "bg.muted",
		color: "fg.default",
		fontSize: "xs",
		fontWeight: "bold",
		fontVariantNumeric: "tabular-nums",
	},
});

/** Something is happening and there is no saying how much is left. */
export const spinner = defineRecipe({
	className: "spinner",
	description: "Indeterminate progress",
	base: {
		display: "inline-block",
		flexShrink: 0,
		borderRadius: "full",
		borderWidth: "2px",
		borderColor: "currentColor",
		borderRightColor: "transparent",
		animation: "spin 0.8s linear infinite",
	},
	variants: { size: { sm: { w: "3.5", h: "3.5" }, md: { w: "4", h: "4" }, lg: { w: "6", h: "6" } } },
	defaultVariants: { size: "md" },
});
