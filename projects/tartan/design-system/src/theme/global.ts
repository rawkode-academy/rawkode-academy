import { defineGlobalStyles } from "@pandacss/dev";

/** The page's ground, type and a few things no component owns. */
export const globalCss = defineGlobalStyles({
	"html, body": {
		bg: "bg.canvas",
		color: "fg.default",
		fontFamily: "body",
		fontSize: "md",
		colorScheme: "light",
		_dark: { colorScheme: "dark" },
	},
	"html[data-theme=dark]": { colorScheme: "dark" },
	"html[data-theme=light]": { colorScheme: "light" },
	"::selection": { bg: "bg.selected" },
	"code, kbd, pre, samp": { fontFamily: "mono" },
	"input[type=checkbox], input[type=radio], input[type=range], progress": { accentColor: "var(--colors-accent-solid)" },
	"time, [data-numeric]": { fontVariantNumeric: "tabular-nums" },
	".sr-only": { srOnly: true },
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
});
