/** Style fragments that several recipes share. */

export const transition = (property: string) => ({
	transitionProperty: property,
	transitionDuration: "fast",
	transitionTimingFunction: "default",
});

/** One line, cut short with an ellipsis. */
export const cut = { minW: "0", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" } as const;

/** A link in running text or beside a heading. */
export const link = {
	color: "accent.fg",
	cursor: "pointer",
	borderRadius: "xs",
	focusRing: "outside",
	_hover: { textDecoration: "underline", textUnderlineOffset: "3px" },
} as const;

/** A link inside a sentence, where colour alone wouldn't tell it from the words around it. */
export const inlineLink = {
	color: "accent.fg",
	borderRadius: "xs",
	focusRing: "outside",
	textDecoration: "underline",
	textDecorationColor: "accent.border",
	textUnderlineOffset: "3px",
	_hover: { textDecorationColor: "currentColor" },
} as const;

/** The title of a row: plain ink, underlined when the row can be pressed and is. */
export const rowTitle = {
	color: "fg.default",
	fontWeight: "semibold",
	borderRadius: "xs",
	focusRing: "outside",
	"&:is(a, button):hover, [data-row]:hover &": { textDecoration: "underline", textUnderlineOffset: "3px" },
} as const;

/** Menus, popovers, lists: anything that floats over the page. */
export const floating = {
	zIndex: "popover",
	bg: "bg.raised",
	color: "fg.default",
	borderWidth: "1px",
	borderColor: "border.default",
	borderRadius: "lg",
	boxShadow: "overlay",
	outline: "none",
	animation: "popIn",
} as const;

/** A row inside one of those. */
export const listItem = {
	position: "relative",
	display: "flex",
	alignItems: "center",
	gap: "2",
	w: "full",
	minH: "8",
	px: "3",
	py: "1",
	fontSize: "control",
	textAlign: "left",
	borderRadius: "sm",
	cursor: "pointer",
	outline: "none",
	userSelect: "none",
	"&[data-highlighted]": { bg: "bg.selected" },
	"&[data-disabled]": { opacity: 0.55, cursor: "not-allowed" },
} as const;
