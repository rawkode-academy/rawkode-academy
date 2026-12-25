import { defineRecipe, defineSlotRecipe } from "@pandacss/dev";
import { inlineLink, transition } from "./shared.ts";

/** A bordered block, for the rare thing that has to stand apart from the page. */
export const card = defineSlotRecipe({
	className: "card",
	description: "Surfaces",
	slots: ["root", "header", "title", "body", "footer"],
	base: {
		root: { bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", borderRadius: "lg", overflow: "hidden" },
		header: { display: "flex", alignItems: "center", justifyContent: "space-between", gap: "3", px: "5", pt: "4" },
		title: { fontWeight: "bold" },
		body: { px: "5", py: "4" },
		footer: { display: "flex", gap: "2.5", justifyContent: "flex-end", flexWrap: "wrap", px: "5", pb: "4" },
	},
});

/** Tabs between panels of one thing. Pages of a repository are links, not tabs. */
export const tabs = defineSlotRecipe({
	className: "tabs",
	description: "Tab lists",
	slots: ["list", "tab", "panel"],
	base: {
		list: {
			display: "flex",
			gap: "5",
			borderBottomWidth: "1px",
			borderColor: "border.default",
			overflowX: "auto",
			overflowY: "hidden",
			scrollbarWidth: "none",
		},
		tab: {
			display: "inline-flex",
			alignItems: "center",
			gap: "2",
			color: "fg.muted",
			whiteSpace: "nowrap",
			cursor: "pointer",
			borderBottomWidth: "2px",
			borderColor: "transparent",
			...transition("color, border-color"),
			focusRing: "inside",
			_hover: { color: "fg.default" },
			"&[aria-current=page], &[aria-selected=true]": { color: "fg.default", fontWeight: "semibold", borderColor: "accent.solid" },
			"&:disabled": { opacity: 0.55, cursor: "not-allowed" },
		},
		panel: { pt: "4", focusRing: "outside" },
	},
	variants: { size: { sm: { tab: { h: "8", fontSize: "sm" } }, md: { tab: { h: "10", fontSize: "md" } } } },
	defaultVariants: { size: "md" },
});

/** A control with its label, help and error. */
export const formField = defineSlotRecipe({
	className: "form-field",
	description: "Labels, hints and errors around a control",
	slots: ["root", "label", "required", "optional", "help", "error", "counter"],
	base: {
		root: { display: "flex", flexDirection: "column", gap: "1.5", minW: "0" },
		label: { display: "flex", alignItems: "baseline", gap: "1.5", fontWeight: "semibold" },
		required: { color: "danger.fg" },
		optional: { fontWeight: "normal", color: "fg.muted" },
		help: { fontSize: "sm", color: "fg.muted", textWrap: "pretty" },
		error: { display: "flex", alignItems: "center", gap: "1.5", fontSize: "sm", color: "danger.fg", fontWeight: "medium" },
		counter: { ml: "auto", fontSize: "sm", fontWeight: "normal", color: "fg.muted", fontVariantNumeric: "tabular-nums" },
	},
});

/** Records in rows and columns. */
export const table = defineSlotRecipe({
	className: "table",
	description: "Tables of records",
	slots: ["wrapper", "root", "head", "header", "body", "row", "cell", "caption", "sort"],
	base: {
		wrapper: { w: "full", overflowX: "auto" },
		root: { w: "full", borderCollapse: "separate", borderSpacing: "0" },
		head: {},
		header: {
			h: "9",
			pr: "4",
			textAlign: "left",
			fontWeight: "normal",
			color: "fg.muted",
			whiteSpace: "nowrap",
			borderBottomWidth: "1px",
			borderColor: "border.default",
			"&[data-numeric]": { textAlign: "right" },
			"&:last-child": { pr: "0" },
		},
		body: {},
		row: {
			"&[data-interactive]": { cursor: "pointer", _hover: { bg: "bg.hover" }, focusRing: "inside" },
			"&[aria-selected=true]": { bg: "bg.selected" },
		},
		cell: { py: "2", pr: "4", verticalAlign: "top", "&[data-numeric]": { textAlign: "right" }, "&:last-child": { pr: "0" } },
		caption: { captionSide: "bottom", pt: "3", color: "fg.muted", textAlign: "left" },
		sort: {
			display: "inline-flex",
			alignItems: "center",
			gap: "1",
			color: "inherit",
			cursor: "pointer",
			borderRadius: "sm",
			focusRing: "outside",
			_hover: { color: "fg.default" },
		},
	},
	variants: { density: { compact: { cell: { py: "1" } }, comfortable: {} } },
	defaultVariants: { density: "comfortable" },
});

const notice = (name: string) => ({ root: { bg: `${name}.subtle` }, icon: { color: `${name}.fg` } });

/** Something true about this page now, and what to do about it. */
export const alert = defineSlotRecipe({
	className: "alert",
	description: "Inline notices",
	slots: ["root", "icon", "content", "title", "description", "actions"],
	base: {
		root: { display: "flex", alignItems: "flex-start", flexWrap: "wrap", gap: "3", px: "4", py: "3", borderRadius: "md" },
		icon: { mt: "4px", flexShrink: 0 },
		content: { flex: "1 1 16rem", minW: "0" },
		title: { fontWeight: "semibold" },
		description: { textWrap: "pretty" },
		actions: { display: "flex", gap: "2", flexShrink: 0, alignSelf: "center" },
	},
	variants: {
		tone: {
			neutral: { root: { bg: "bg.muted" }, icon: { color: "fg.muted" } },
			info: notice("info"),
			success: notice("success"),
			warning: notice("warning"),
			danger: notice("danger"),
		},
	},
	defaultVariants: { tone: "info" },
});

/** Nothing here yet, and what would put something here. */
export const emptyState = defineSlotRecipe({
	className: "empty-state",
	description: "Empty states",
	slots: ["root", "icon", "title", "description", "actions"],
	base: {
		root: { display: "flex", flexDirection: "column", alignItems: "flex-start", gap: "1", py: "2" },
		icon: { color: "fg.muted", mb: "1" },
		title: { fontWeight: "semibold" },
		description: { color: "fg.muted", maxW: "prose", textWrap: "pretty" },
		actions: { display: "flex", flexWrap: "wrap", gap: "2.5", mt: "3" },
	},
});

/** A README, a description, a comment: rendered Markdown. */
export const prose = defineRecipe({
	className: "prose",
	description: "Rendered Markdown",
	base: {
		maxW: "[43.75rem]",
		textWrap: "pretty",
		overflowWrap: "break-word",
		"& > :first-child": { mt: "0" },
		"& p, & ul, & ol, & pre, & blockquote, & table": { mt: "2.5" },
		"& h1, & h2": { mt: "7", fontSize: "2xl", fontWeight: "bold" },
		"& h3": { mt: "5.5", fontSize: "lg", fontWeight: "bold" },
		"& h4, & h5, & h6": { mt: "5", fontWeight: "bold" },
		"& ul, & ol": { pl: "5.5" },
		"& ul": { listStyleType: "disc" },
		"& ol": { listStyleType: "decimal" },
		"& li": { mt: "1" },
		"& a": inlineLink,
		"& strong, & b": { fontWeight: "bold" },
		"& code": { fontFamily: "mono", fontSize: "[0.94em]" },
		"& pre": { fontFamily: "mono", fontSize: "code", bg: "bg.subtle", px: "4", py: "3", borderRadius: "md", overflowX: "auto" },
		"& pre code": { fontSize: "[1em]" },
		"& blockquote": { pl: "4", borderLeftWidth: "2px", borderColor: "border.strong", color: "fg.muted" },
		"& hr": { my: "6", borderTopWidth: "1px", borderColor: "border.default" },
		"& img": { maxW: "full" },
		"& th, & td": { pr: "5", py: "1.5", textAlign: "left", verticalAlign: "top" },
		"& th": { color: "fg.muted", fontWeight: "normal", borderBottomWidth: "1px", borderColor: "border.default" },
	},
	variants: { size: { md: {}, lg: { fontSize: "lg" } } },
	defaultVariants: { size: "md" },
});
