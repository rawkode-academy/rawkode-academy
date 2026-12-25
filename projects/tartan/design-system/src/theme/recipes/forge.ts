import { defineRecipe, defineSlotRecipe } from "@pandacss/dev";
import { cut, inlineLink, link, rowTitle } from "./shared.ts";

/**
 * Every page: the thing on the left, the work around it on the right. They sit side by side
 * while both fit, one above the other when they don't, and on a phone a switch at the bottom
 * shows one at a time.
 */
export const page = defineSlotRecipe({
	className: "page",
	description: "The two-sided page",
	slots: ["root", "main", "aside", "title", "switch", "switchItem"],
	base: {
		root: { display: "flex", flexWrap: "wrap", minH: "100dvh", color: "fg.default", bg: "bg.canvas" },
		main: {
			"--page-gutter": "clamp(1.25rem, 2.8vw, 2.5rem)",
			flex: "999 1 40rem",
			minW: "0",
			px: "var(--page-gutter)",
			pb: "12",
			bg: "bg.canvas",
		},
		aside: {
			"--page-gutter": "clamp(1.25rem, 2.3vw, 2rem)",
			flex: "1 1 33.25rem",
			minW: "0",
			px: "var(--page-gutter)",
			pb: "12",
			bg: "bg.work",
		},
		title: { display: "none", mt: "2", fontSize: "2xl", fontWeight: "bold", letterSpacing: "-0.01em", textWrap: "balance" },
		switch: { display: "none" },
		switchItem: {
			flex: "1",
			minH: "12",
			px: "3",
			borderRadius: "md",
			fontWeight: "semibold",
			cursor: "pointer",
			focusRing: "outside",
			"&[aria-pressed=true]": { bg: "accent.solid", color: "accent.contrast" },
		},
	},
	variants: {
		/** The side a phone shows. */
		side: { main: { aside: { mdDown: { display: "none" } } }, work: { main: { mdDown: { display: "none" } } } },
		/** Whether a phone gets the switch; without it the sides stack there too. */
		switchable: {
			true: {
				main: { mdDown: { flexBasis: "full", pb: "28" } },
				aside: { mdDown: { flexBasis: "full", pb: "28" } },
				title: { mdDown: { display: "block" } },
				switch: {
					mdDown: {
						position: "fixed",
						insetX: "0",
						bottom: "0",
						zIndex: "header",
						display: "flex",
						gap: "2",
						px: "4",
						pt: "2.5",
						pb: "max(0.75rem, env(safe-area-inset-bottom))",
						bg: "bg.work",
						borderTopWidth: "1px",
						borderColor: "border.default",
					},
				},
			},
		},
	},
	defaultVariants: { side: "main", switchable: true },
});

/** The path at the top of the page. It is the navigation: there is no sidebar and no tabs. */
export const place = defineSlotRecipe({
	className: "place",
	description: "The path to where you are",
	slots: ["root", "home", "step", "link", "separator", "menuTrigger"],
	base: {
		root: { display: "flex", alignItems: "center", gap: "2", minH: "15", minW: "0" },
		home: { fontWeight: "bold", fontSize: "lg", borderRadius: "xs", focusRing: "outside", flexShrink: 0 },
		step: { display: "inline-flex", alignItems: "center", gap: "2", minW: "0", "&:last-of-type": { flexShrink: 0 } },
		link: { ...cut, borderRadius: "xs", focusRing: "outside", _hover: { textDecoration: "underline", textUnderlineOffset: "3px" }, "span:last-child > &[aria-current]": { fontWeight: "semibold" } },
		separator: { color: "fg.muted", userSelect: "none" },
		menuTrigger: {
			display: "inline-flex",
			alignItems: "center",
			gap: "1",
			minH: "6",
			minW: "0",
			fontWeight: "semibold",
			whiteSpace: "nowrap",
			borderRadius: "xs",
			cursor: "pointer",
			focusRing: "outside",
			_hover: { textDecoration: "underline", textUnderlineOffset: "3px" },
		},
	},
});

/** Search, New, the inbox and you, level with the path. */
export const tools = defineSlotRecipe({
	className: "tools",
	description: "The tools at the top of the work side",
	slots: ["root", "search", "inbox", "dot", "you"],
	base: {
		root: { display: "flex", alignItems: "center", gap: "3", minH: "15" },
		search: { flex: "1", minW: "0" },
		inbox: { position: "relative", display: "inline-grid", placeItems: "center", w: "8", h: "8", borderRadius: "md", focusRing: "outside", _hover: { bg: "bg.hover" } },
		you: { display: "inline-flex", borderRadius: "full", cursor: "pointer", focusRing: "outside" },
		dot: { position: "absolute", top: "3px", right: "3px", w: "2", h: "2", borderRadius: "full", bg: "danger.solid", boxShadow: "0 0 0 2px token(colors.bg.work)" },
	},
});

/** The page's own name, a line about it, and what you can do to it. */
export const pageTitle = defineSlotRecipe({
	className: "page-title",
	description: "Page titles",
	slots: ["root", "text", "title", "number", "summary", "actions"],
	base: {
		root: { display: "flex", alignItems: "center", flexWrap: "wrap", gap: "4", mt: "4.5" },
		text: { flex: "1 1 12rem", minW: "0" },
		title: { fontSize: { base: "2xl", md: "3xl" }, fontWeight: "bold", letterSpacing: "-0.01em", textWrap: "balance", overflowWrap: "anywhere" },
		number: { fontWeight: "normal", color: "fg.muted" },
		summary: { color: "fg.muted", mt: "0.5" },
		actions: { display: "flex", alignItems: "center", flexWrap: "wrap", gap: "2.5" },
	},
});

/** A heading, a count beside it and one link at the far end. */
export const section = defineSlotRecipe({
	className: "section",
	description: "Sections of a side",
	slots: ["root", "head", "title", "count", "from", "action", "body"],
	base: {
		root: { mt: "8.5", "[data-page-top] + &": { mt: "5" } },
		head: { display: "flex", alignItems: "baseline", flexWrap: "wrap", columnGap: "2", mb: "1.5" },
		title: { fontSize: "md", fontWeight: "bold" },
		count: { color: "fg.muted" },
		from: { color: "fg.muted" },
		action: { ml: "auto", "& > :is(a, button)": link },
		body: {},
	},
	variants: {
		/** The one thing on this page that wants doing. */
		lead: { true: { title: { fontSize: "xl", lineHeight: "1.75rem" }, count: { flexBasis: "full" }, head: { mb: "3" } } },
	},
});

/** A pull request, an issue, a build: its state, its name and one line about it. */
export const item = defineSlotRecipe({
	className: "item",
	description: "Rows of work",
	slots: ["root", "mark", "body", "title", "meta", "end"],
	base: {
		root: {
			display: "flex",
			alignItems: "flex-start",
			gap: "2.5",
			w: "full",
			py: "2",
			textAlign: "left",
			"&[data-row]": { px: "3", mx: "-3", w: "calc(100% + 1.5rem)", borderRadius: "md", cursor: "pointer", focusRing: "outside", _hover: { bg: "bg.hover" } },
			"&:is([aria-pressed=true], [aria-current])": { bg: "bg.selected" },
		},
		mark: { display: "flex", alignItems: "center", h: "6", flexShrink: 0 },
		body: { flex: "1", minW: "0" },
		title: { ...rowTitle, display: "inline" },
		meta: { display: "block", fontSize: "sm", color: "fg.muted" },
		end: { alignSelf: "center", color: "fg.muted", fontVariantNumeric: "tabular-nums", flexShrink: 0 },
	},
	variants: { size: { sm: { root: { py: "0.5", fontSize: "sm" }, mark: { h: "[1.3125rem]" }, title: { fontWeight: "normal" } }, md: {} } },
	defaultVariants: { size: "md" },
});

/** The state of something, told by its shape first and its colour second. */
export const statusMark = defineRecipe({
	className: "status-mark",
	description: "State marks",
	base: { display: "inline-block", flexShrink: 0, "& [data-turning]": { transformOrigin: "center", animation: "spin 1.6s linear infinite" } },
	variants: {
		status: {
			open: { color: "accent.fg" },
			draft: { color: "fg.muted" },
			waiting: { color: "warning.fg" },
			running: { color: "warning.fg" },
			passed: { color: "success.fg" },
			failed: { color: "danger.fg" },
			landed: { color: "closed.fg" },
			closed: { color: "fg.muted" },
			issue: { color: "accent.fg" },
			todo: { color: "fg.muted" },
		},
	},
	defaultVariants: { status: "todo" },
});

/** Files and folders, the change that last touched each, and when. */
export const fileList = defineSlotRecipe({
	className: "file-list",
	description: "Files in a folder",
	slots: ["root", "row", "name", "link", "icon", "change", "when", "more"],
	base: {
		root: { w: "full", tableLayout: "fixed", borderCollapse: "separate", borderSpacing: "0" },
		row: {},
		name: { w: { base: "64%", md: "27%" }, py: "1.5", pr: "3" },
		link: { display: "flex", alignItems: "center", gap: "2.5", minW: "0", borderRadius: "xs", focusRing: "outside", "& > span": { ...cut, fontWeight: "semibold" }, _hover: { "& > span": { textDecoration: "underline", textUnderlineOffset: "3px" } } },
		icon: { flexShrink: 0, color: "fg.muted", "&[data-kind=folder]": { color: "closed.fg", "& path": { fill: "closed.subtle" } } },
		change: { ...cut, display: { base: "none", md: "table-cell" }, w: "56%", py: "1.5", pr: "4", color: "fg.muted" },
		when: { w: { base: "36%", md: "17%" }, py: "1.5", textAlign: "right", color: "fg.muted", whiteSpace: "nowrap" },
		more: { ...link, display: "inline-flex", mt: "2", ml: "6.5" },
	},
});

/** Lines of a file. `data-selected` lights the lines of the change you picked. */
export const code = defineSlotRecipe({
	className: "code",
	description: "Source and diffs",
	slots: ["root", "line", "number", "sign", "text", "skipped", "expand", "comment", "action"],
	base: {
		root: { w: "full", fontFamily: "mono", fontSize: "code", tableLayout: "fixed", borderCollapse: "separate", borderSpacing: "0", tabSize: "4" },
		line: {
			"&[data-selected]": { bg: "bg.selected" },
			"&[data-kind=added]": { bg: "diff.added" },
			"&[data-kind=removed]": { bg: "diff.removed" },
		},
		number: { w: "[3.75rem]", pr: "2.5", textAlign: "right", color: "fg.muted", fontVariantNumeric: "tabular-nums", userSelect: "none", verticalAlign: "top" },
		sign: { w: "7", textAlign: "center", color: "fg.muted", userSelect: "none", verticalAlign: "top", "[data-kind=added] > &": { color: "success.fg" }, "[data-kind=removed] > &": { color: "danger.fg" } },
		text: { whiteSpace: "pre-wrap", overflowWrap: "anywhere", pr: "4" },
		skipped: { bg: "diff.skipped", color: "fg.muted" },
		expand: { py: "0.5", cursor: "pointer", textDecoration: "underline", textUnderlineOffset: "3px", borderRadius: "xs", focusRing: "outside", _hover: { color: "fg.default" } },
		comment: { fontFamily: "body", fontSize: "md", bg: "bg.work", py: "3.5", pr: "var(--page-gutter, 1rem)", whiteSpace: "normal" },
		action: {
			display: "block",
			w: "full",
			textAlign: "right",
			borderRadius: "xs",
			cursor: "pointer",
			focusRing: "inside",
			_hover: { color: "accent.fg", textDecoration: "underline", textUnderlineOffset: "3px" },
		},
	},
	variants: { wrap: { false: { text: { whiteSpace: "pre", overflowX: "hidden", textOverflow: "ellipsis" } } } },
});

/** The steps of a build, each with its log inside. */
export const steps = defineSlotRecipe({
	className: "steps",
	description: "Build steps and their logs",
	slots: ["root", "step", "trigger", "name", "time", "arrow", "log"],
	base: {
		root: { borderBottomWidth: "1px", borderColor: "border.default" },
		step: { borderTopWidth: "1px", borderColor: "border.default" },
		trigger: { display: "flex", alignItems: "center", gap: "3", w: "full", py: "2.5", px: "var(--page-gutter, 0)", textAlign: "left", cursor: "pointer", focusRing: "inside", _hover: { bg: "bg.hover" }, "&:disabled": { cursor: "default", bg: "transparent" } },
		name: { ...cut, flex: "1", fontFamily: "mono", fontSize: "[0.94rem]" },
		time: { color: "fg.muted", fontVariantNumeric: "tabular-nums" },
		arrow: { color: "fg.muted", transitionProperty: "rotate", transitionDuration: "fast", "[data-state=open] > &": { rotate: "180deg" } },
		log: { pb: "3", pl: "calc(var(--page-gutter, 0px) + 1.75rem)", pr: "var(--page-gutter, 0)", fontFamily: "mono", fontSize: "log", color: "fg.muted", whiteSpace: "pre", overflowX: "auto", focusRing: "inside", "&[hidden]": { display: "none" } },
	},
});

/** The one tartan thing: a repository's activity, woven. */
export const weave = defineSlotRecipe({
	className: "weave",
	description: "Woven activity",
	slots: ["root", "ground", "weekend", "month", "label", "thread"],
	base: {
		root: { display: "block", w: "full", h: "auto" },
		ground: { fill: "weave.ground" },
		weekend: { fill: "weave.weekend" },
		month: { fill: "weave.month", opacity: 0.75 },
		label: { fill: "fg.muted", fontFamily: "body", fontSize: "[13px]" },
		thread: { fill: "weave.thread" },
	},
});

/** Facts about a thing: a name, then its value. */
export const facts = defineSlotRecipe({
	className: "facts",
	description: "Names and values",
	slots: ["root", "row", "name", "value"],
	base: {
		root: {},
		row: { display: "flex", gap: "3", py: "1.25" },
		name: { flexShrink: 0, w: "[6.875rem]", color: "fg.muted" },
		value: { flex: "1", minW: "0", overflowWrap: "anywhere", "& a": link },
	},
});

/** What happened, oldest first. */
export const timeline = defineSlotRecipe({
	className: "timeline",
	description: "Conversations and history",
	slots: ["root", "event", "what", "when", "comment", "head"],
	base: {
		root: {},
		event: { display: "flex", gap: "3", py: "1" },
		what: { flex: "1", minW: "0", "& a": inlineLink },
		when: { color: "fg.muted", whiteSpace: "nowrap" },
		comment: { display: "flex", gap: "3", py: "3" },
		head: { display: "flex", gap: "2", flexWrap: "wrap", "& > :first-child": { fontWeight: "semibold" } },
	},
});

/** A repository's own icon. */
export const repoIcon = defineRecipe({
	className: "repo-icon",
	description: "Repository icons",
	base: { display: "inline-block", flexShrink: 0, borderRadius: "22%", objectFit: "cover" },
	variants: { size: { sm: { w: "6", h: "6" }, md: { w: "10", h: "10" }, lg: { w: "15", h: "15" } } },
	defaultVariants: { size: "md" },
});

/** Inline link, for when there is no recipe around it that styles one. */
export const textLink = defineRecipe({ className: "text-link", description: "Links", base: link });
