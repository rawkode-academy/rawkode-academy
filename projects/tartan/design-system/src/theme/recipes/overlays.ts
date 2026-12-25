import { defineRecipe, defineSlotRecipe } from "@pandacss/dev";
import { cut, floating, listItem, transition } from "./shared.ts";

/** Actions, or places to go, in a list that drops from a control. */
export const menu = defineSlotRecipe({
	className: "menu",
	description: "Menus",
	slots: ["content", "item", "icon", "indicator", "label", "separator", "shortcut", "search", "meta", "empty"],
	base: {
		content: { ...floating, minW: "48", maxW: "min(24rem, calc(100vw - 1rem))", maxH: "var(--available-height)", overflowY: "auto", p: "1" },
		item: { ...listItem, "&[data-danger]": { color: "danger.fg", "&[data-highlighted]": { bg: "danger.subtle" } } },
		icon: { color: "fg.muted", flexShrink: 0, "[data-danger] &": { color: "inherit" } },
		indicator: { w: "4", display: "inline-grid", placeItems: "center", color: "accent.fg", flexShrink: 0 },
		label: { px: "3", pt: "2", pb: "1", fontSize: "sm", color: "fg.muted" },
		separator: { h: "1px", my: "1", mx: "-1", bg: "border.default" },
		shortcut: { ml: "auto", pl: "4" },
		search: { p: "1", pb: "2" },
		meta: { ...cut, flexShrink: 0, maxW: "50%", ml: "auto", pl: "4", color: "fg.muted" },
		empty: { px: "3", py: "2", color: "fg.muted", fontSize: "control" },
	},
});

/** A panel beside the control that opened it. */
export const popover = defineSlotRecipe({
	className: "popover",
	description: "Popovers",
	slots: ["content", "header", "title", "body", "arrow"],
	base: {
		content: {
			...floating,
			w: "var(--popover-width, 20rem)",
			maxW: "calc(100vw - 1rem)",
			maxH: "var(--available-height)",
			overflowY: "auto",
		},
		header: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: "2", pl: "4", pr: "2", pt: "2.5" },
		title: { fontWeight: "bold" },
		body: { px: "4", py: "3" },
		arrow: { "--arrow-size": "10px", "--arrow-background": "token(colors.bg.raised)" },
	},
});

/** A hint. Never the only place something is said. */
export const tooltip = defineRecipe({
	className: "tooltip",
	description: "Tooltips",
	base: {
		zIndex: "tooltip",
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		maxW: "xs",
		px: "2.5",
		py: "1",
		borderRadius: "md",
		bg: "fg.default",
		color: "bg.canvas",
		fontSize: "sm",
		textWrap: "pretty",
		animation: "fadeIn",
		"&[hidden]": { display: "none" },
		"&[data-instant]": { animation: "none" },
	},
});

/** A dialog in the middle, near the top, or as a sheet at the side. */
export const dialog = defineSlotRecipe({
	className: "dialog",
	description: "Dialogs and sheets",
	slots: ["overlay", "positioner", "content", "header", "title", "description", "close", "body", "footer"],
	base: {
		overlay: { position: "fixed", inset: "0", zIndex: "overlay", bg: "bg.scrim", animation: "fadeIn" },
		positioner: { position: "fixed", inset: "0", zIndex: "modal", display: "flex", overflow: "hidden" },
		content: {
			display: "flex",
			flexDirection: "column",
			w: "full",
			maxH: "calc(100dvh - 2rem)",
			bg: "bg.raised",
			color: "fg.default",
			borderWidth: "1px",
			borderColor: "border.default",
			boxShadow: "dialog",
			outline: "none",
		},
		header: { display: "flex", alignItems: "flex-start", gap: "3", px: "6", pt: "5", pb: "3", "& > :first-child": { flex: "1", minW: "0" } },
		title: { fontSize: "xl", fontWeight: "bold", textWrap: "balance" },
		description: { mt: "1", color: "fg.muted", textWrap: "pretty" },
		close: { mt: "-0.5", mr: "-2" },
		body: { flex: "1", minH: "0", overflowY: "auto", px: "6", py: "1", "&:last-child": { pb: "6" } },
		footer: { display: "flex", justifyContent: "flex-end", flexWrap: "wrap", gap: "2.5", px: "6", pt: "4", pb: "5" },
	},
	variants: {
		placement: {
			center: {
				positioner: { alignItems: { base: "flex-end", sm: "center" }, justifyContent: "center", p: { base: "0", sm: "4" } },
				content: { borderRadius: { base: "0", sm: "lg" }, animation: { base: "sheetUp", sm: "dialogIn" } },
			},
			top: {
				positioner: { alignItems: "flex-start", justifyContent: "center", px: { base: "2", sm: "4" }, pt: { base: "2", sm: "12vh" } },
				content: { borderRadius: "lg", animation: "dialogIn", maxH: "calc(88vh - 1rem)" },
			},
			right: {
				positioner: { justifyContent: "flex-end" },
				content: { h: "100dvh", maxH: "100dvh", borderWidth: "0", borderLeftWidth: "1px", animation: "sheetIn" },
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

/** Selects and comboboxes: the control, and the list it opens. */
export const listbox = defineSlotRecipe({
	className: "listbox",
	description: "Selects and comboboxes",
	slots: ["root", "trigger", "value", "placeholder", "icon", "content", "viewport", "item", "itemText", "indicator", "group", "label", "separator", "empty", "search", "input", "chips", "chip", "chipRemove"],
	base: {
		root: { position: "relative", minW: "0", w: "full" },
		trigger: {
			display: "flex",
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
			fontSize: "control",
			textAlign: "left",
			cursor: "pointer",
			...transition("border-color"),
			_hover: { borderColor: "border.strong" },
			"&:focus-visible, &:has(input:focus-visible)": { outline: "2px solid token(colors.focus)", outlineOffset: "2px" },
			"&[aria-invalid=true], &[data-invalid]": { borderColor: "danger.solid" },
			"&:disabled, &[data-disabled]": { opacity: 0.6, cursor: "not-allowed" },
		},
		value: { ...cut, flex: "1", display: "flex", alignItems: "center", gap: "2" },
		placeholder: { color: "fg.muted" },
		icon: { display: "inline-grid", placeItems: "center", color: "fg.muted", flexShrink: 0, cursor: "inherit" },
		content: {
			...floating,
			minW: "var(--reference-width)",
			maxW: "calc(100vw - 1rem)",
			maxH: "min(22rem, var(--available-height))",
			overflow: "hidden",
			display: "flex",
			flexDirection: "column",
		},
		viewport: { p: "1", overflowY: "auto", outline: "none" },
		item: { ...listItem, "&[data-state=checked]": { fontWeight: "semibold" } },
		itemText: { ...cut, flex: "1", display: "flex", alignItems: "center", gap: "2" },
		indicator: { w: "4", display: "inline-grid", placeItems: "center", color: "accent.fg", flexShrink: 0, ml: "auto", "&[hidden]": { display: "none" } },
		group: {},
		label: { px: "3", pt: "2", pb: "1", fontSize: "sm", color: "fg.muted" },
		separator: { h: "1px", my: "1", mx: "-1", bg: "border.default" },
		empty: { px: "3", py: "3", color: "fg.muted", fontSize: "control" },
		search: { display: "flex", alignItems: "center", gap: "2", px: "3", h: "10", borderBottomWidth: "1px", borderColor: "border.default", color: "fg.muted" },
		input: { flex: "1", minW: "16", h: "full", bg: "transparent", border: "none", outline: "none", color: "fg.default", fontSize: "control", _placeholder: { color: "fg.muted", opacity: 1 } },
		chips: { display: "flex", flexWrap: "wrap", alignItems: "center", gap: "1", flex: "1", minW: "0", py: "1" },
		chip: { pr: "0.5", "&[data-highlighted]": { outline: "2px solid token(colors.focus)" } },
		chipRemove: { display: "inline-grid", placeItems: "center", w: "4", h: "4", borderRadius: "sm", cursor: "pointer", color: "inherit", focusRing: "outside", _hover: { bg: "bg.active" } },
	},
	variants: { size: { sm: { trigger: { minH: "8", fontSize: "sm" } }, md: { trigger: { minH: "9" } } } },
	defaultVariants: { size: "md" },
});

/** What just happened, for a moment. */
export const toast = defineSlotRecipe({
	className: "toast",
	description: "Short-lived notices",
	slots: ["viewport", "root", "content", "icon", "body", "title", "description", "action", "close"],
	base: {
		viewport: { zIndex: "toast", outline: "none" },
		root: {
			w: "min(24rem, calc(100vw - 2rem))",
			borderRadius: "lg",
			borderWidth: "1px",
			borderColor: "border.default",
			bg: "bg.raised",
			color: "fg.default",
			boxShadow: "overlay",
			focusRing: "outside",
			translate: "var(--x) var(--y)",
			scale: "var(--scale)",
			opacity: "var(--opacity)",
			zIndex: "var(--z-index)",
			height: "var(--height)",
			willChange: "translate, opacity, scale",
			transitionProperty: "translate, scale, opacity, height",
			transitionDuration: "slow",
			transitionTimingFunction: "default",
			"&[data-state=closed]": { transitionDuration: "normal" },
		},
		icon: { mt: "4px", flexShrink: 0 },
		content: { display: "flex", alignItems: "flex-start", gap: "3", py: "3", pl: "4", pr: "2" },
		body: { flex: "1", minW: "0" },
		title: { fontWeight: "semibold" },
		description: { fontSize: "control" },
		action: { mt: "2" },
		close: { ml: "auto" },
	},
	variants: {
		tone: {
			neutral: { icon: { color: "fg.muted" } },
			info: { icon: { color: "info.fg" } },
			success: { icon: { color: "success.fg" } },
			warning: { icon: { color: "warning.fg" } },
			danger: { icon: { color: "danger.fg" } },
		},
	},
	defaultVariants: { tone: "neutral" },
});
