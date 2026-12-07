/**
 * Shared classes for Settings' panels: a card with a body, rows divided by quiet rules, and a
 * footer that carries the panel's action. Static, so Panda extracts each one.
 */
import { css } from "styled-system/css";

export const panel = {
	root: css({
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "xl",
		boxShadow: "xs",
		overflow: "hidden",
		minW: 0,
	}),
	body: css({ display: "grid", gap: "5", p: { base: "4", sm: "5" } }),
	footer: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "space-between",
		flexWrap: "wrap",
		gap: "3",
		px: { base: "4", sm: "5" },
		py: "3",
		minH: "14",
		borderTopWidth: "1px",
		borderColor: "border.subtle",
		bg: "bg.subtle",
	}),
	note: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty", flex: "1 1 16rem", minW: 0, "& code": { fontSize: "xs" } }),
	actions: css({ display: "flex", gap: "2", ml: "auto", flexWrap: "wrap" }),
	/** A list of rows inside a panel, flush to its edges. */
	rows: css({ display: "grid", "& > li + li": { borderTopWidth: "1px", borderColor: "border.subtle" } }),
	row: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		px: { base: "4", sm: "5" },
		py: "3.5",
		minW: 0,
		flexWrap: { base: "wrap", sm: "nowrap" },
	}),
	/** A square tile with an icon, leading a row. */
	tile: css({
		display: "grid",
		placeItems: "center",
		w: "9",
		h: "9",
		flexShrink: 0,
		borderRadius: "lg",
		bg: "bg.subtle",
		borderWidth: "1px",
		borderColor: "border.default",
		color: "fg.muted",
	}),
	main: css({ display: "grid", gap: "0.5", minW: 0, flex: "1 1 12rem" }),
	primary: css({ display: "flex", alignItems: "center", gap: "2", flexWrap: "wrap", fontWeight: "medium", color: "fg.default", minW: 0 }),
	meta: css({
		display: "flex",
		flexWrap: "wrap",
		alignItems: "center",
		columnGap: "1.5",
		fontSize: "sm",
		color: "fg.muted",
		"& > * + *::before": { content: '"·"', mr: "1.5", color: "fg.subtle" },
	}),
	/** Shown from small screens up, to keep a row's meta to one line on a phone. */
	wide: css({ display: { base: "none", sm: "inline" } }),
	label: css({ fontSize: "md", fontWeight: "medium", color: "fg.default" }),
	help: css({ fontSize: "sm", color: "fg.muted", textWrap: "pretty" }),
	text: css({ fontSize: "md", color: "fg.muted", textWrap: "pretty", maxW: "prose" }),
	empty: css({ px: { base: "4", sm: "5" }, py: "6", fontSize: "md", color: "fg.muted", textAlign: "center" }),
	divider: css({ borderTopWidth: "1px", borderColor: "border.subtle" }),
};
