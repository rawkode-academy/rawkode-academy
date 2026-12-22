/** How a rendered document reads, whichever markup it was written in. */
import { css } from "styled-system/css";

export const prose = css({
	// Keeps whatever a document positions inside the document.
	contain: "layout",
	lineHeight: "relaxed",
	wordBreak: "break-word",
	"& > * + *": { mt: "3" },
	"& h1, & h2, & h3, & h4": { fontWeight: "semibold", mt: "5" },
	"& h1": { fontSize: "2xl" },
	"& h2": { fontSize: "xl", pb: "1", borderBottomWidth: "1px", borderColor: "border.default" },
	"& h3": { fontSize: "lg" },
	"& ul": { listStyle: "disc", pl: "5" },
	"& ol": { listStyle: "decimal", pl: "5" },
	"& li + li": { mt: "1" },
	"& a": { color: "accent.fg", textDecoration: "underline", textUnderlineOffset: "2px" },
	"& code": { fontSize: "0.85em", bg: "bg.subtle", px: "1", py: "0.5", borderRadius: "sm" },
	"& pre": { bg: "bg.subtle", p: "3", borderRadius: "md", overflowX: "auto", fontSize: "sm" },
	"& pre code": { bg: "transparent", p: 0 },
	"& blockquote": { borderLeftWidth: "3px", borderColor: "border.strong", pl: "3", color: "fg.muted" },
	"& table": { borderCollapse: "collapse", fontSize: "md" },
	"& th, & td": { borderWidth: "1px", borderColor: "border.default", px: "2", py: "1" },
	"& hr": { borderColor: "border.default" },
	"& img": { maxW: "full", borderRadius: "md" },
	"& input[type=checkbox]": { mr: "1.5" },
});
