/**
 * How each `tartan-ui@2` node shows: one component per node type, in [`renderers`](). Display
 * nodes map to the Sett recipes and `ui/*` primitives (tones to badge and alert variants);
 * rich nodes reuse the forge's own components. Nothing here reads anything but tokens and
 * recipes: an extension cannot style the page, and its documents carry no HTML.
 */

import { defineAsyncComponent, type Component, type PropType, defineComponent, h, type VNode } from "vue";
import { RouterLink, useRouter } from "vue-router";
import { css, cx } from "styled-system/css";
import { badge, button, card } from "styled-system/recipes";
import MarkdownView from "../issues/MarkdownView.vue";
import PersonDisplay from "../PersonDisplay.vue";
import CodeBlock from "../ui/CodeBlock.vue";
import EmptyState from "../ui/EmptyState.vue";
import Icon from "../ui/Icon.vue";
import { iconFor } from "../../lib/icons.ts";
import { openPageDialog, useShortcut } from "../../lib/page-dialog.ts";
import { useUiContext } from "../../lib/ui-context.ts";
import {
	type Cell,
	isNode,
	isTone,
	type NodeOf,
	type NodeType,
	type Tone,
	type UiNode,
} from "../../lib/tartan-ui.ts";
import UiBoard from "./UiBoard.vue";
import UiButton from "./UiButton.vue";
import UiField from "./UiField.vue";
import UiFilterBar from "./UiFilterBar.vue";
import UiCompose from "./UiCompose.vue";
import UiForm from "./UiForm.vue";
import UiHeading from "./UiHeading.vue";
import UiMarkdownEditor from "./UiMarkdownEditor.vue";
import UiPropertyEditor from "./UiPropertyEditor.vue";
import UiQuery from "./UiQuery.vue";
import UiSplit from "./UiSplit.vue";
import UiTimeline from "./UiTimeline.vue";

/** A node's text colour by tone. */
export const toneText: Record<Tone, string> = {
	neutral: css({ color: "fg.default" }),
	muted: css({ color: "fg.muted" }),
	info: css({ color: "info.fg" }),
	success: css({ color: "success.fg" }),
	warning: css({ color: "warning.fg" }),
	danger: css({ color: "danger.fg" }),
};

/** A badge's recipe variant by tone. */
export const toneBadge = (tone: Tone | undefined): string => badge({ tone: isTone(tone) ? tone : "neutral" });

/** Renders any node by its type; an unknown type shows nothing (the forge refuses them anyway). */
export const UiNodeView = defineComponent({
	name: "UiNode",
	props: { node: { type: Object as PropType<UiNode>, required: true } },
	setup(props) {
		return () => {
			const renderer = renderers()[props.node.t] as Component | undefined;
			return renderer ? h(renderer, { node: props.node }) : null;
		};
	},
});

/** A table cell or a key/value value: text, a number, nothing, or a node. */
export const UiCell = defineComponent({
	name: "UiCell",
	props: { cell: { type: [String, Number, Object, null] as PropType<Cell>, default: null } },
	setup(props) {
		return () => {
			const cell = props.cell;
			if (cell === null || cell === undefined || cell === "") return h("span", { class: css({ color: "fg.subtle" }) }, "—");
			if (isNode(cell)) return h(UiNodeView, { node: cell });
			return typeof cell === "number" ? h("span", { "data-numeric": "" }, cell.toLocaleString()) : String(cell);
		};
	},
});

const children = (nodes: UiNode[]): VNode[] => nodes.map((node) => h(UiNodeView, { node }));

const node = <T extends NodeType>(t: T, render: (node: NodeOf<T>) => VNode | VNode[] | string | null) =>
	defineComponent({
		name: `Ui-${t}`,
		props: { node: { type: Object as PropType<NodeOf<T>>, required: true } },
		setup: (props) => () => render(props.node),
	});

const GAPS = { none: "0", small: "2", medium: "4", large: "6" } as const;
const stackGap = {
	none: css({ gap: "0" }),
	small: css({ gap: "2" }),
	medium: css({ gap: "4" }),
	large: css({ gap: "6" }),
} satisfies Record<keyof typeof GAPS, string>;
const rowGap = {
	none: css({ gap: "0" }),
	small: css({ gap: "1.5" }),
	medium: css({ gap: "3" }),
	large: css({ gap: "5" }),
} satisfies Record<keyof typeof GAPS, string>;
const rowAlign = {
	start: css({ justifyContent: "flex-start" }),
	center: css({ justifyContent: "center" }),
	end: css({ justifyContent: "flex-end" }),
	between: css({ justifyContent: "space-between" }),
	baseline: css({ alignItems: "baseline" }),
};

const styles = {
	stack: css({ display: "grid", gridTemplateColumns: "minmax(0, 1fr)", alignContent: "start" }),
	row: css({ display: "flex", flexWrap: "wrap", alignItems: "center", minW: 0 }),
	grid: css({
		display: "grid",
		gap: "4",
		gridTemplateColumns: { base: "minmax(0, 1fr)", md: "repeat(var(--cols), minmax(0, 1fr))" },
	}),
	cardBody: css({ display: "grid", gap: "3" }),
	section: css({ display: "grid", gap: "3", scrollMarginTop: "20" }),
	sectionTitle: css({ fontSize: "lg", fontWeight: "semibold", letterSpacing: "-0.01em" }),
	divider: css({ borderColor: "border.default", my: "1" }),
	nav: css({
		display: "flex",
		gap: "1",
		flexWrap: { base: "nowrap", md: "wrap" },
		alignItems: "center",
		overflowX: { base: "auto", md: "visible" },
		scrollbarWidth: "none",
		maxW: "full",
	}),
	navItem: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		h: "8",
		px: "3",
		borderRadius: "sm",
		borderWidth: "1px",
		borderColor: "transparent",
		color: "fg.muted",
		fontSize: "md",
		fontWeight: "medium",
		whiteSpace: "nowrap",
		transitionProperty: "background-color, color, border-color",
		transitionDuration: "fast",
		focusRing: "outside",
		_hover: { bg: "bg.hover", color: "fg.default" },
		"&[aria-current=page]": { bg: "bg.surface", borderColor: "border.default", color: "fg.default", boxShadow: "xs" },
		"& svg": { color: "fg.subtle" },
	}),
	navNote: css({ fontSize: "sm", color: "fg.subtle", fontWeight: "normal" }),
	linkKey: css({
		display: { base: "none", md: "inline-grid" },
		ml: "1",
		px: "1",
		minW: "4",
		h: "4",
		placeItems: "center",
		borderRadius: "sm",
		borderWidth: "1px",
		borderColor: "currentColor",
		fontFamily: "mono",
		fontSize: "xs",
		lineHeight: 1,
		opacity: 0.65,
	}),
	plainLink: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		color: "fg.muted",
		fontSize: "md",
		w: "fit-content",
		_hover: { color: "accent.fg" },
		focusRing: "outside",
		borderRadius: "sm",
	}),
	text: css({ textWrap: "pretty", wordBreak: "break-word" }),
	mono: css({ fontFamily: "mono", fontSize: "sm" }),
	label: css({ fontSize: "sm", fontWeight: "medium", color: "fg.muted" }),
	link: css({
		color: "accent.fg",
		fontWeight: "medium",
		textDecoration: "underline",
		textDecorationColor: "accent.border",
		textUnderlineOffset: "2px",
		_hover: { textDecorationColor: "currentColor" },
		focusRing: "outside",
		borderRadius: "sm",
	}),
	stat: css({
		display: "grid",
		gap: "0.5",
		minW: "28",
		px: "4",
		py: "3",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		boxShadow: "xs",
	}),
	statValue: css({ fontSize: "2xl", fontWeight: "semibold", lineHeight: "tight", fontVariantNumeric: "tabular-nums" }),
	statLabel: css({ fontSize: "sm", color: "fg.muted" }),
	kv: css({
		display: "grid",
		gridTemplateColumns: "minmax(6rem, max-content) minmax(0, 1fr)",
		columnGap: "6",
		fontSize: "md",
		alignItems: "baseline",
		"& dt, & dd": { py: "2", borderTopWidth: "1px", borderColor: "border.subtle" },
		"& dt:first-of-type, & dt:first-of-type + dd": { borderTopWidth: "0", pt: "0" },
		"& dt": { color: "fg.muted", whiteSpace: "nowrap" },
		"& dd": { minW: 0, display: "flex", alignItems: "center", gap: "1.5", flexWrap: "wrap", overflowWrap: "anywhere" },
	}),
	alert: css({
		display: "grid",
		gridTemplateColumns: "auto minmax(0, 1fr)",
		gap: "2",
		p: "3",
		borderWidth: "1px",
		borderRadius: "lg",
		fontSize: "md",
	}),
	alertTitle: css({ fontWeight: "semibold" }),
	alertBody: css({ gridColumn: "2", color: "fg.muted" }),
	tableWrap: css({
		position: "relative",
		overflowX: "auto",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
	}),
	table: css({
		w: "full",
		borderCollapse: "collapse",
		fontSize: "md",
		"& th": {
			textAlign: "left",
			fontWeight: "semibold",
			fontSize: "sm",
			color: "fg.muted",
			px: "4",
			py: "2",
			bg: "bg.subtle",
			borderBottomWidth: "1px",
			borderColor: "border.default",
			whiteSpace: "nowrap",
		},
		"& td": { px: "4", py: "2.5", borderTopWidth: "1px", borderColor: "border.default", verticalAlign: "middle" },
		"& tr:first-child td": { borderTopWidth: 0 },
	}),
	list: css({
		display: "grid",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		overflow: "hidden",
		"& > li": { px: "4", py: "2.5", display: "flex", alignItems: "center", gap: "2", minW: 0 },
		"& > li + li": { borderTopWidth: "1px", borderColor: "border.default" },
	}),
};

const alertTone: Record<Tone, string> = {
	neutral: css({ bg: "bg.subtle", borderColor: "border.default" }),
	muted: css({ bg: "bg.surface", borderColor: "border.default", color: "fg.muted" }),
	info: css({ bg: "info.subtle", borderColor: "info.border", "& > svg": { color: "info.fg" } }),
	success: css({ bg: "success.subtle", borderColor: "success.border", "& > svg": { color: "success.fg" } }),
	warning: css({ bg: "warning.subtle", borderColor: "warning.border", "& > svg": { color: "warning.fg" } }),
	danger: css({ bg: "danger.subtle", borderColor: "danger.border", "& > svg": { color: "danger.fg" } }),
};

/** An id for a section's heading, so a link (`#new-issue`) can point at it. */
export const anchorOf = (title: string): string =>
	title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");

/**
 * A link: underlined text, or with `variant` a button (`primary` for the view's main action).
 * A text link with an icon is a quiet navigation link (`← All issues`). With `dialog` a page of
 * the web opens in a dialog over this one (a click with a modifier still opens the page), and
 * `shortcut` follows the link from the keyboard.
 */
const UiLink = defineComponent({
	name: "Ui-link",
	props: { node: { type: Object as PropType<NodeOf<"link">>, required: true } },
	setup(props) {
		const context = useUiContext();
		const router = useRouter();
		const follow = () => {
			const target = context.link(props.node.href);
			if (!target || !("to" in target)) return;
			if (props.node.dialog) openPageDialog(target.to, props.node.text);
			else void router.push(target.to);
		};
		useShortcut(() => props.node.shortcut, follow);
		const onClick = (event: MouseEvent) => {
			if (!props.node.dialog || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
			event.preventDefault();
			follow();
		};
		return () => {
			const n = props.node;
			const target = context.link(n.href);
			if (!target) return h("span", { title: "Not a link the forge opens" }, n.text);
			const variant = n.variant ?? "text";
			const look =
				variant === "primary"
					? button({ variant: "solid" })
					: variant === "button"
					? button()
					: n.icon
					? styles.plainLink
					: styles.link;
			const content = () => [
				n.icon ? h(Icon, { name: iconFor(n.icon), size: variant === "text" ? 14 : 16 }) : null,
				" ",
				n.text,
				n.shortcut && variant !== "text" ? h("kbd", { class: styles.linkKey, "aria-hidden": "true" }, n.shortcut.toUpperCase()) : null,
			];
			if ("to" in target) {
				return h(
					RouterLink,
					{
						to: target.to,
						class: look,
						title: n.shortcut ? `${n.text} (${n.shortcut.toUpperCase()})` : undefined,
						"aria-keyshortcuts": n.shortcut,
						"aria-haspopup": n.dialog ? "dialog" : undefined,
						// Before the router link's own handler, which leaves a prevented click alone.
						onClickCapture: onClick,
					},
					content,
				);
			}
			return h("a", { href: target.href, class: look, target: "_blank", rel: "noopener noreferrer" }, [
				...content(),
				" ",
				h(Icon, { name: "external", size: 12 }),
			]);
		};
	},
});

/** Links between the extension's views, as pills; the current one is marked. */
const UiNav = defineComponent({
	name: "Ui-nav",
	props: { node: { type: Object as PropType<NodeOf<"nav">>, required: true } },
	setup(props) {
		const context = useUiContext();
		return () =>
			h("nav", { class: styles.nav, "aria-label": props.node.label ?? "Views" }, props.node.items.map((item) => {
				const target = context.link(item.href);
				const content = () => [
					h(Icon, { name: iconFor(item.icon ?? "link"), size: 14 }),
					" ",
					item.text,
					item.note ? h("span", { class: styles.navNote }, item.note) : null,
				];
				const look = styles.navItem;
				if (!target) return h("span", { class: look }, content());
				if ("to" in target) {
					return h(RouterLink, { to: target.to, class: look, "aria-current": item.current ? "page" : undefined }, content);
				}
				return h("a", { href: target.href, class: look, target: "_blank", rel: "noopener noreferrer" }, content());
			}));
	},
});

let table: Record<NodeType, Component> | undefined;

/**
 * Every node type's renderer; a test checks it covers the schema's node set. Built on first
 * use: the rich nodes render nodes themselves, so their modules import this one.
 */
export const renderers = (): Record<NodeType, Component> => (table ??= {
	stack: node("stack", (n) => h("div", { class: cx(styles.stack, stackGap[n.gap ?? "medium"]) }, children(n.children))),
	row: node("row", (n) =>
		h("div", { class: cx(styles.row, rowGap[n.gap ?? "small"], rowAlign[n.align ?? "start"]) }, children(n.children))),
	grid: node("grid", (n) =>
		h("div", { class: styles.grid, style: { "--cols": String(Math.min(Math.max(n.cols ?? 2, 1), 12)) } }, children(n.children))),
	card: node("card", (n) => {
		const recipe = card();
		return h("section", { class: recipe.root }, [
			n.title ? h("div", { class: recipe.header }, h("h3", { class: recipe.title }, n.title)) : null,
			h("div", { class: cx(recipe.body, styles.cardBody) }, children(n.children)),
		]);
	}),
	section: node("section", (n) =>
		h("section", { class: styles.section, id: anchorOf(n.title) }, [
			h("h3", { class: styles.sectionTitle }, n.title),
			...children(n.children),
		])),
	divider: node("divider", () => h("hr", { class: styles.divider })),
	heading: UiHeading,
	text: node("text", (n) =>
		h("p", { class: cx(styles.text, n.mono && styles.mono, n.tone && isTone(n.tone) && toneText[n.tone]) }, n.text)),
	label: node("label", (n) => h("span", { class: styles.label }, n.text)),
	badge: node("badge", (n) => h("span", { class: toneBadge(n.tone) }, n.text)),
	empty: node("empty", (n) => h(EmptyState, { icon: "inbox", title: n.text, description: n.body })),
	markdown: node("markdown", (n) => h(MarkdownView, { source: n.md })),
	code: node("code", (n) => h(CodeBlock, { code: n.text, language: n.lang })),
	link: UiLink,
	person: node("person", (n) => h(PersonDisplay, { node: n })),
	stat: node("stat", (n) =>
		h("div", { class: styles.stat }, [
			h("span", { class: cx(styles.statValue, n.tone && isTone(n.tone) && toneText[n.tone]) }, n.value.toLocaleString()),
			h("span", { class: styles.statLabel }, n.label),
		])),
	kv: node("kv", (n) =>
		h("dl", { class: styles.kv }, n.items.flatMap((item) => [h("dt", item.k), h("dd", h(UiCell, { cell: item.v }))]))),
	alert: node("alert", (n) =>
		h("div", { class: cx(styles.alert, alertTone[isTone(n.tone) ? n.tone : "neutral"]), role: n.tone === "danger" ? "alert" : "status" }, [
			h(Icon, { name: n.tone === "success" ? "check" : "alert" }),
			h("div", { class: styles.alertTitle }, n.title),
			n.body ? h("div", { class: styles.alertBody }, h(UiNodeView, { node: n.body })) : null,
		])),
	table: node("table", (n) =>
		h("div", { class: styles.tableWrap }, h("table", { class: styles.table }, [
			h("thead", h("tr", n.columns.map((c) => h("th", { scope: "col" }, c)))),
			h("tbody", n.rows.map((row) => h("tr", row.map((cell) => h("td", h(UiCell, { cell })))))),
		]))),
	list: node("list", (n) => h("ul", { class: styles.list, role: "list" }, n.items.map((item) => h("li", h(UiNodeView, { node: item }))))),
	button: UiButton,
	form: UiForm,
	input: UiField,
	textarea: UiField,
	select: UiField,
	checkbox: UiField,
	board: UiBoard,
	markdownLibrary: defineAsyncComponent(() => import("./UiMarkdownLibrary.vue")),
	propertyEditor: UiPropertyEditor,
	markdownEditor: UiMarkdownEditor,
	diff: defineAsyncComponent(() => import("./UiDiff.vue")),
	query: UiQuery,
	timeline: UiTimeline,
	filterBar: UiFilterBar,
	nav: UiNav,
	split: UiSplit,
	compose: UiCompose,
	accessChanges: defineAsyncComponent(() => import("./UiAccessChanges.vue")),
	reviewDraft: defineAsyncComponent(() => import("./UiReviewDraft.vue")),
	specReview: defineAsyncComponent(() => import("./UiSpecReview.vue")),
	decisionLog: defineAsyncComponent(() => import("./UiDecisionLog.vue")),
});
