/** The sidebar tree's row styles, shared by its node, project and tab rows. */
import { css } from "styled-system/css";

export const treeStyles = {
	children: css({ display: "grid", gap: "0.5" }),
	row: css({ display: "flex", alignItems: "center", gap: "1", minH: "8", borderRadius: "md", _hover: { bg: "bg.hover" } }),
	toggle: css({
		display: "inline-grid",
		placeItems: "center",
		w: "5",
		h: "5",
		flexShrink: 0,
		color: "fg.muted",
		borderRadius: "sm",
		cursor: "pointer",
		focusRing: "outside",
	}),
	label: css({
		display: "flex",
		alignItems: "center",
		gap: "1.5",
		flex: 1,
		minW: 0,
		py: "1",
		pr: "2",
		color: "fg.muted",
		overflow: "hidden",
		whiteSpace: "nowrap",
		borderRadius: "sm",
		cursor: "pointer",
		textAlign: "left",
	}),
	link: css({
		display: "flex",
		alignItems: "center",
		gap: "1.5",
		flex: 1,
		minW: 0,
		py: "1",
		pr: "2",
		color: "fg.default",
		overflow: "hidden",
		textOverflow: "ellipsis",
		whiteSpace: "nowrap",
		borderRadius: "sm",
		focusRing: "outside",
	}),
	current: css({ bg: "bg.active", fontWeight: "medium", "& a": { color: "fg.default" }, "& svg": { color: "accent.fg" } }),
	within: css({ fontWeight: "medium" }),
	icon: css({ color: "fg.subtle", flexShrink: 0 }),
	name: css({ flex: 1, minW: 0, overflow: "hidden", textOverflow: "ellipsis" }),
	count: css({ color: "fg.subtle", fontSize: "xs", fontVariantNumeric: "tabular-nums", flexShrink: 0 }),
	muted: css({ color: "fg.muted", fontSize: "xs", py: "1" }),
};

/** A row's left padding at `depth`. */
export const indent = (depth: number) => ({ paddingLeft: `${depth * 12}px` });
/** A row without a toggle, lined up with its siblings' names. */
export const leafIndent = (depth: number) => ({ paddingLeft: `${depth * 12 + 20}px` });
