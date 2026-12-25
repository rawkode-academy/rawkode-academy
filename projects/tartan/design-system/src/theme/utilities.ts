import { defineUtility } from "@pandacss/dev";
import { TYPE } from "./tokens.ts";

/** A font size brings its line height, unless the same style sets `lineHeight` itself. */
export const fontSize = defineUtility({
	className: "fs",
	values: "fontSizes",
	transform(value, { raw }) {
		const leading = TYPE[raw as keyof typeof TYPE]?.[1];
		return leading ? { fontSize: value, lineHeight: leading } : { fontSize: value };
	},
});

/**
 * The focus ring, for keyboard focus only: `outside` the element, `inside` it (rows and
 * scrolled lists), or `within` a container whose control has focus.
 */
export const focusRing = defineUtility({
	className: "focus-ring",
	values: ["outside", "inside", "within"],
	transform(value: string) {
		const ring = { outline: "2px solid var(--colors-focus)", outlineOffset: value === "inside" ? "-2px" : "2px" };
		if (value === "within") return { "&:has(:focus-visible)": ring };
		return { outline: "none", "&:focus-visible": ring };
	},
});
