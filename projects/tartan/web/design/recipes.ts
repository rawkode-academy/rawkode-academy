/**
 * Sett's component recipes beyond the basics in panda.config.ts: overlays (menu, popover,
 * dialog, tooltip, toast), form parts (form field, select, combobox, checkbox, radio), tables
 * and the spinner. The Vue components in src/components/ds wrap Reka UI primitives with these,
 * so the recipes style Reka's `data-state`, `data-highlighted` and `data-disabled` attributes.
 */
import { defineRecipe, defineSlotRecipe } from "@pandacss/dev";

const transition = (property: string) => ({
	transitionProperty: property,
	transitionDuration: "fast",
	transitionTimingFunction: "default",
});

/** A floating surface: menus, popovers, select and combobox lists. */
const floating = {
	bg: "bg.raised",
	color: "fg.default",
	borderWidth: "1px",
	borderColor: "border.default",
	borderRadius: "lg",
	boxShadow: "overlay",
	zIndex: "popover",
	transformOrigin: "var(--reka-popper-transform-origin, var(--reka-dropdown-menu-content-transform-origin))",
	"&[data-state=open]": { animation: "popIn" },
	"&[data-state=closed]": { animation: "popOut" },
} as const;

/** A row in a menu or list that the keyboard and pointer highlight. */
const listItem = {
	display: "flex",
	alignItems: "center",
	gap: "2",
	minH: "8",
	px: "2",
	borderRadius: "md",
	fontSize: "md",
	color: "fg.default",
	cursor: "pointer",
	userSelect: "none",
	outline: "none",
	scrollMarginBlock: "1",
	"&[data-highlighted]": { bg: "bg.subtle" },
	"&[data-disabled]": { color: "fg.subtle", cursor: "not-allowed", pointerEvents: "none" },
} as const;

export const menu = defineSlotRecipe({
	className: "menu",
	description: "Dropdown and context menus",
	slots: ["content", "item", "label", "separator", "shortcut", "icon", "indicator"],
	base: {
		content: { ...floating, minW: "48", maxW: "xs", p: "1" },
		item: {
			...listItem,
			"&[data-danger]": { color: "danger.fg", "&[data-highlighted]": { bg: "danger.subtle" } },
		},
		label: { px: "2", pt: "2", pb: "1", fontSize: "xs", fontWeight: "semibold", color: "fg.subtle", textTransform: "uppercase", letterSpacing: "0.04em" },
		separator: { h: "1px", my: "1", mx: "-1", bg: "border.default" },
		shortcut: { ml: "auto", pl: "4", display: "inline-flex", gap: "1", color: "fg.subtle", fontSize: "sm" },
		icon: { color: "fg.muted", flexShrink: 0 },
		indicator: { w: "4", display: "inline-grid", placeItems: "center", color: "accent.fg", flexShrink: 0 },
	},
});

export const popover = defineSlotRecipe({
	className: "popover",
	description: "Popovers anchored to a control",
	slots: ["content", "arrow", "header", "title", "body", "close"],
	base: {
		content: { ...floating, w: "var(--popover-width, 20rem)", maxW: "calc(100vw - 1rem)", outline: "none" },
		arrow: { fill: "bg.raised", stroke: "border.default" },
		header: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: "2", px: "3", pt: "3", pb: "1" },
		title: { fontSize: "md", fontWeight: "semibold" },
		body: { p: "3" },
		close: { ml: "auto" },
	},
});

export const tooltip = defineRecipe({
	className: "tooltip",
	description: "Short hints for a control",
	base: {
		zIndex: "tooltip",
		maxW: "xs",
		px: "2",
		py: "1",
		borderRadius: "md",
		bg: "fg.default",
		color: "bg.canvas",
		fontSize: "sm",
		fontWeight: "medium",
		boxShadow: "sm",
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		"&[data-state=delayed-open], &[data-state=instant-open]": { animation: "fadeIn" },
		"&[data-state=closed]": { animation: "fadeOut" },
	},
});

export const dialog = defineSlotRecipe({
	className: "dialog",
	description: "Modal dialogs and side sheets",
	slots: ["overlay", "positioner", "content", "header", "title", "description", "body", "footer", "close"],
	base: {
		overlay: {
			position: "fixed",
			inset: "0",
			zIndex: "overlay",
			bg: "bg.scrim",
			backdropFilter: "blur(2px)",
			"&[data-state=open]": { animation: "fadeIn" },
			"&[data-state=closed]": { animation: "fadeOut" },
		},
		positioner: { position: "fixed", inset: "0", zIndex: "modal", display: "flex", pointerEvents: "none" },
		content: {
			pointerEvents: "auto",
			position: "relative",
			display: "flex",
			flexDirection: "column",
			bg: "bg.raised",
			borderWidth: "1px",
			borderColor: "border.default",
			boxShadow: "dialog",
			outline: "none",
			maxH: "calc(100dvh - 2rem)",
		},
		header: { display: "flex", alignItems: "flex-start", gap: "3", px: "5", pt: "5", pb: "3" },
		title: { fontSize: "xl", fontWeight: "semibold", color: "fg.default", textWrap: "balance" },
		description: { mt: "1", color: "fg.muted", fontSize: "md", textWrap: "pretty" },
		body: { px: "5", pb: "5", overflowY: "auto", flex: "1", minH: "0" },
		footer: {
			display: "flex",
			flexWrap: "wrap",
			justifyContent: "flex-end",
			alignItems: "center",
			gap: "2",
			px: "5",
			py: "3",
			borderTopWidth: "1px",
			borderColor: "border.default",
			bg: "bg.subtle",
		},
		close: { ml: "auto", mt: "-1", mr: "-2" },
	},
	variants: {
		placement: {
			center: {
				positioner: { alignItems: { base: "flex-end", sm: "center" }, justifyContent: "center", p: { base: "0", sm: "4" } },
				content: {
					w: "full",
					borderRadius: { base: "0", sm: "xl" },
					borderTopRadius: "xl",
					"&[data-state=open]": { animation: { base: "sheetUp", sm: "dialogIn" } },
					"&[data-state=closed]": { animation: "fadeOut" },
				},
			},
			// Near the top, where the eye already is: the command palette.
			top: {
				positioner: { alignItems: "flex-start", justifyContent: "center", p: { base: "2", sm: "4" }, pt: { base: "2", sm: "12vh" } },
				content: {
					w: "full",
					borderRadius: "xl",
					"&[data-state=open]": { animation: "dialogIn" },
					"&[data-state=closed]": { animation: "fadeOut" },
				},
			},
			right: {
				positioner: { justifyContent: "flex-end" },
				content: {
					h: "100dvh",
					maxH: "100dvh",
					w: "full",
					borderRightWidth: "0",
					borderTopLeftRadius: { base: "0", sm: "xl" },
					borderBottomLeftRadius: { base: "0", sm: "xl" },
					"&[data-state=open]": { animation: "sheetIn" },
					"&[data-state=closed]": { animation: "fadeOut" },
				},
			},
		},
		size: {
			sm: { content: { maxW: { sm: "sm" } } },
			md: { content: { maxW: { sm: "lg" } } },
			lg: { content: { maxW: { sm: "2xl" } } },
			xl: { content: { maxW: { sm: "4xl" } } },
		},
	},
	defaultVariants: { placement: "center", size: "md" },
});

/** A labelled form control with its help text and error. */
export const formField = defineSlotRecipe({
	className: "form-field",
	description: "Labels, hints and errors around a control",
	slots: ["root", "label", "required", "optional", "help", "error", "counter"],
	base: {
		root: { display: "flex", flexDirection: "column", gap: "1.5", minW: "0" },
		label: { display: "flex", alignItems: "baseline", gap: "1", fontSize: "md", fontWeight: "medium", color: "fg.default" },
		required: { color: "danger.fg" },
		optional: { fontWeight: "normal", color: "fg.subtle", fontSize: "sm" },
		help: { fontSize: "sm", color: "fg.muted", textWrap: "pretty" },
		error: { display: "flex", alignItems: "center", gap: "1", fontSize: "sm", color: "danger.fg", fontWeight: "medium" },
		counter: { ml: "auto", fontSize: "sm", color: "fg.subtle", fontVariantNumeric: "tabular-nums" },
	},
});

/** A select's trigger and list, and a combobox's input and list. */
export const listbox = defineSlotRecipe({
	className: "listbox",
	description: "Selects and comboboxes",
	slots: ["trigger", "value", "placeholder", "icon", "content", "viewport", "item", "itemText", "indicator", "group", "label", "separator", "empty", "input", "chips"],
	base: {
		trigger: {
			display: "inline-flex",
			alignItems: "center",
			gap: "2",
			w: "full",
			minW: "0",
			bg: "bg.surface",
			color: "fg.default",
			borderWidth: "1px",
			borderColor: "border.default",
			borderRadius: "md",
			px: "3",
			fontSize: "md",
			textAlign: "left",
			cursor: "pointer",
			...transition("border-color, box-shadow"),
			_hover: { borderColor: "border.strong" },
			"&:focus-visible, &:focus-within:has(input:focus-visible), &[data-state=open]": {
				outline: "none",
				borderColor: "accent.solid",
				boxShadow: "0 0 0 3px token(colors.accent.ring)",
			},
			"&[aria-invalid=true], &[data-invalid]": { borderColor: "danger.solid" },
			"&[data-disabled]": { opacity: 0.6, cursor: "not-allowed" },
		},
		value: { flex: "1", minW: "0", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", display: "inline-flex", alignItems: "center", gap: "2" },
		placeholder: { color: "fg.subtle" },
		icon: { color: "fg.subtle", flexShrink: 0 },
		content: {
			...floating,
			minW: "var(--reka-select-trigger-width, var(--reka-combobox-trigger-width))",
			maxH: "min(22rem, var(--reka-select-content-available-height, var(--reka-combobox-content-available-height)))",
			overflow: "hidden",
			display: "flex",
			flexDirection: "column",
		},
		viewport: { p: "1", overflowY: "auto" },
		item: { ...listItem, pr: "2", "&[data-state=checked]": { fontWeight: "medium" } },
		itemText: { flex: "1", minW: "0", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap", display: "inline-flex", alignItems: "center", gap: "2" },
		indicator: { w: "4", display: "inline-grid", placeItems: "center", color: "accent.fg", flexShrink: 0, ml: "auto" },
		group: {},
		label: { px: "2", pt: "2", pb: "1", fontSize: "xs", fontWeight: "semibold", color: "fg.subtle", textTransform: "uppercase", letterSpacing: "0.04em" },
		separator: { h: "1px", my: "1", mx: "-1", bg: "border.default" },
		empty: { px: "2", py: "3", color: "fg.muted", fontSize: "md", textAlign: "center" },
		input: {
			flex: "1",
			minW: "16",
			h: "full",
			bg: "transparent",
			border: "none",
			outline: "none",
			color: "fg.default",
			fontSize: "md",
			_placeholder: { color: "fg.subtle" },
		},
		chips: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "1", flex: "1", minW: "0", py: "1" },
	},
	variants: {
		size: {
			sm: { trigger: { minH: "8" } },
			md: { trigger: { minH: "9" } },
		},
	},
	defaultVariants: { size: "md" },
});

/** Checkboxes and radio buttons: a box or circle beside a label. */
export const check = defineSlotRecipe({
	className: "check",
	description: "Checkboxes and radio buttons",
	slots: ["root", "control", "indicator", "label", "description"],
	base: {
		root: { display: "inline-flex", alignItems: "flex-start", gap: "2", cursor: "pointer", "&[data-disabled]": { cursor: "not-allowed", opacity: 0.6 } },
		control: {
			display: "inline-grid",
			placeItems: "center",
			flexShrink: 0,
			w: "4",
			h: "4",
			mt: "0.5",
			bg: "bg.surface",
			borderWidth: "1px",
			borderColor: "border.strong",
			color: "accent.contrast",
			cursor: "inherit",
			...transition("background-color, border-color"),
			focusRing: "outside",
			_hover: { borderColor: "fg.subtle" },
			"&[data-state=checked], &[data-state=indeterminate]": { bg: "accent.solid", borderColor: "accent.solid" },
		},
		indicator: { display: "grid", placeItems: "center" },
		label: { fontSize: "md", color: "fg.default", userSelect: "none" },
		description: { fontSize: "sm", color: "fg.muted" },
	},
	variants: {
		shape: {
			box: { control: { borderRadius: "sm" } },
			circle: {
				control: {
					borderRadius: "full",
					"&[data-state=checked]": { bg: "bg.surface", borderColor: "accent.solid", borderWidth: "5px" },
				},
			},
		},
	},
	defaultVariants: { shape: "box" },
});

/** Data tables: a header row, hoverable body rows and a sticky header when scrolled. */
export const table = defineSlotRecipe({
	className: "table",
	description: "Tables of records",
	slots: ["wrapper", "root", "head", "header", "body", "row", "cell", "caption", "sort"],
	base: {
		wrapper: { w: "full", overflowX: "auto", borderWidth: "1px", borderColor: "border.default", borderRadius: "lg", bg: "bg.surface" },
		root: { w: "full", borderCollapse: "separate", borderSpacing: "0", fontSize: "md" },
		head: { bg: "bg.subtle" },
		header: {
			position: "sticky",
			top: "0",
			zIndex: "1",
			bg: "bg.subtle",
			h: "9",
			px: "3",
			textAlign: "left",
			fontSize: "sm",
			fontWeight: "medium",
			color: "fg.muted",
			whiteSpace: "nowrap",
			borderBottomWidth: "1px",
			borderColor: "border.default",
			"&[data-numeric]": { textAlign: "right" },
		},
		body: {},
		row: {
			...transition("background-color"),
			"&:not(:last-child) > td": { borderBottomWidth: "1px", borderColor: "border.default" },
			"&[data-interactive]": { cursor: "pointer", _hover: { bg: "bg.subtle" } },
			"&[aria-selected=true]": { bg: "accent.subtle" },
		},
		cell: { h: "11", px: "3", py: "2", verticalAlign: "middle", color: "fg.default", "&[data-numeric]": { textAlign: "right" } },
		caption: { captionSide: "bottom", p: "3", fontSize: "sm", color: "fg.muted", textAlign: "left" },
		sort: {
			display: "inline-flex",
			alignItems: "center",
			gap: "1",
			color: "inherit",
			font: "inherit",
			cursor: "pointer",
			borderRadius: "sm",
			focusRing: "outside",
			_hover: { color: "fg.default" },
		},
	},
	variants: {
		density: {
			compact: { cell: { h: "9", py: "1" }, header: { h: "8" } },
			comfortable: {},
		},
	},
	defaultVariants: { density: "comfortable" },
});

export const toast = defineSlotRecipe({
	className: "toast",
	description: "Short-lived notices",
	slots: ["viewport", "root", "icon", "title", "description", "action", "close"],
	base: {
		viewport: {
			position: "fixed",
			bottom: "0",
			right: "0",
			zIndex: "toast",
			display: "flex",
			flexDirection: "column",
			gap: "2",
			p: "4",
			w: { base: "full", sm: "24rem" },
			maxW: "100vw",
			m: "0",
			listStyle: "none",
			outline: "none",
		},
		root: {
			display: "flex",
			alignItems: "flex-start",
			gap: "3",
			p: "3",
			pr: "2",
			borderRadius: "lg",
			borderWidth: "1px",
			borderColor: "border.default",
			bg: "bg.raised",
			boxShadow: "overlay",
			"&[data-state=open]": { animation: "toastIn" },
			"&[data-state=closed]": { animation: "fadeOut" },
			"&[data-swipe=move]": { transform: "translateX(var(--reka-toast-swipe-move-x))" },
			"&[data-swipe=end]": { animation: "fadeOut" },
		},
		icon: { mt: "0.5", flexShrink: 0 },
		title: { fontSize: "md", fontWeight: "medium", color: "fg.default" },
		description: { fontSize: "md", color: "fg.muted" },
		action: { mt: "2" },
		close: { ml: "auto" },
	},
	variants: {
		tone: {
			neutral: { icon: { color: "fg.muted" } },
			success: { root: { borderLeftWidth: "3px", borderLeftColor: "success.solid" }, icon: { color: "success.fg" } },
			danger: { root: { borderLeftWidth: "3px", borderLeftColor: "danger.solid" }, icon: { color: "danger.fg" } },
			warning: { root: { borderLeftWidth: "3px", borderLeftColor: "warning.solid" }, icon: { color: "warning.fg" } },
			info: { root: { borderLeftWidth: "3px", borderLeftColor: "info.solid" }, icon: { color: "info.fg" } },
		},
	},
	defaultVariants: { tone: "neutral" },
});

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
		animation: "spin 0.7s linear infinite",
		opacity: 0.8,
	},
	variants: {
		size: { sm: { w: "3.5", h: "3.5" }, md: { w: "4", h: "4" }, lg: { w: "6", h: "6", borderWidth: "2.5px" } },
	},
	defaultVariants: { size: "md" },
});

/** Inline notices inside a page: information, success, warning or danger. */
export const alert = defineSlotRecipe({
	className: "alert",
	description: "Inline notices",
	slots: ["root", "icon", "content", "title", "description", "actions"],
	base: {
		root: { display: "flex", alignItems: "flex-start", gap: "3", p: "3", borderRadius: "lg", borderWidth: "1px" },
		icon: { mt: "0.5", flexShrink: 0 },
		content: { flex: "1", minW: "0", display: "flex", flexDirection: "column", gap: "0.5" },
		title: { fontWeight: "semibold", color: "fg.default" },
		description: { color: "fg.muted", textWrap: "pretty" },
		actions: { display: "flex", gap: "2", flexShrink: 0, alignSelf: "center" },
	},
	variants: {
		tone: {
			neutral: { root: { bg: "bg.subtle", borderColor: "border.default" }, icon: { color: "fg.muted" } },
			info: { root: { bg: "info.subtle", borderColor: "info.border" }, icon: { color: "info.fg" } },
			success: { root: { bg: "success.subtle", borderColor: "success.border" }, icon: { color: "success.fg" } },
			warning: { root: { bg: "warning.subtle", borderColor: "warning.border" }, icon: { color: "warning.fg" } },
			danger: { root: { bg: "danger.subtle", borderColor: "danger.border" }, icon: { color: "danger.fg" } },
		},
	},
	defaultVariants: { tone: "info" },
});

export const RECIPES = { tooltip, spinner };
export const SLOT_RECIPES = { menu, popover, dialog, formField, listbox, check, table, toast, alert };
