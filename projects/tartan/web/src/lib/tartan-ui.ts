/**
 * `tartan-ui@2`: the documents extensions render and the results of their actions, as
 * `sdk/tartan-ui.schema.json` defines them. That schema is the single source of truth; a test
 * checks that every node type it defines is listed in [`NODE_TYPES`] and has a renderer, and
 * that the tones are the schema's.
 */

import type { PropertyDef, PropertyValue } from "./types.ts";

export type { PropertyDef, PropertyValue };

/** The frozen tones; the web maps each to its palette (badge and alert variants). */
export const TONES = ["neutral", "info", "success", "warning", "danger", "muted"] as const;
export type Tone = (typeof TONES)[number];

/** An intent bound to an action the manifest declares. */
export interface UiAction {
	id: string;
	payload?: Record<string, unknown>;
	confirm?: string;
}

export type Cell = string | number | null | UiNode;

export interface Option {
	value: string;
	label?: string;
}

export type Gap = "none" | "small" | "medium" | "large";

export interface StackNode { t: "stack"; children: UiNode[]; gap?: Gap }
export interface RowNode { t: "row"; children: UiNode[]; gap?: Gap; align?: "start" | "center" | "end" | "between" | "baseline" }
export interface GridNode { t: "grid"; children: UiNode[]; cols?: number }
export interface CardNode { t: "card"; children: UiNode[]; title?: string }
export interface SectionNode { t: "section"; title: string; children: UiNode[] }
export interface DividerNode { t: "divider" }
export interface HeadingNode {
	t: "heading";
	text: string;
	level?: 2 | 3 | 4;
	subtitle?: string;
	/** With `onSave`: the field the edited text is posted as. */
	name?: string;
	maxLength?: number;
	/** Makes the heading editable in place. */
	onSave?: UiAction;
}
export interface TextNode { t: "text"; text: string; tone?: Tone; mono?: boolean }
export interface LabelNode { t: "label"; text: string }
export interface BadgeNode { t: "badge"; text: string; tone?: Tone }
export interface EmptyNode { t: "empty"; text: string; body?: string }
export interface MarkdownNode { t: "markdown"; md: string }
export interface CodeNode { t: "code"; text: string; lang?: string }
export interface LinkNode {
	t: "link";
	text: string;
	href: string;
	icon?: string;
	variant?: "text" | "button" | "primary";
	/** Opens the linked page of the same extension in a dialog over this one. */
	dialog?: boolean;
	/** A key that follows the link while no field has focus. */
	shortcut?: string;
}
export interface PersonNode { t: "person"; account?: string; did?: string }
export interface StatNode { t: "stat"; label: string; value: number; tone?: Tone }
export interface KvNode { t: "kv"; items: { k: string; v: Cell }[] }
export interface AlertNode { t: "alert"; tone: Tone; title: string; body?: UiNode }
export interface TableNode { t: "table"; columns: string[]; rows: Cell[][] }
export interface ListNode { t: "list"; items: UiNode[] }
export interface ButtonNode { t: "button"; text: string; action: UiAction; tone?: Tone }
export interface FormNode { t: "form"; fields: UiNode[]; submit: { text: string; action: UiAction } }

interface FieldBase {
	name: string;
	label?: string;
	required?: boolean;
}
export interface InputNode extends FieldBase {
	t: "input";
	value?: string;
	placeholder?: string;
	inputType?: "text" | "number" | "date" | "url" | "account";
}
export interface TextareaNode extends FieldBase { t: "textarea"; value?: string; placeholder?: string }
export interface SelectNode extends FieldBase {
	t: "select";
	multiple?: boolean;
	value?: string | string[];
	options: Option[];
}
export interface CheckboxNode { t: "checkbox"; name: string; label?: string; value?: boolean }

export interface MarkdownCollection {
	label: string;
	path: string;
	index: string;
	nested?: { path: string; index: string };
	exclude?: string;
	newestFirst?: boolean;
	/** Also list folders that open branches add, read at each branch's tip. */
	branches?: boolean;
	/** Also list folders that proposed commits add, from a read tool, instead of those on branches. */
	proposals?: { tool: string; entity: string };
	/** A Markdown checklist in each folder whose done and total items are shown. */
	progress?: string;
}

/** An index of the level-3 headings under one section of a file, across collections' folders. */
export interface MarkdownOutline {
	label: string;
	file: string;
	section: string;
	/** Paths of the collections to read. */
	from: string[];
}

export interface BoardColumn { id: string; title: string; tone?: Tone }
export interface BoardLane { id: string; title: string; header?: UiNode }
export interface BoardCard {
	id: string;
	column: string;
	lane?: string;
	group?: string;
	title: string;
	/** A short reference shown above the title (`#12`). */
	ref?: string;
	href?: string;
	/** What the card stands for; without `href` it links to the page showing that entity. */
	entity?: { kind: string; id: string };
	payload?: Record<string, unknown>;
	fields?: Cell[];
	badges?: { text: string; tone?: Tone; icon?: string }[];
	/** Property values, shown as chips typed and coloured by the board's `defs`. */
	properties?: Record<string, PropertyValue>;
}
export interface BoardNode {
	t: "board";
	columns: BoardColumn[];
	lanes?: BoardLane[];
	cards: BoardCard[];
	onMove?: UiAction;
	moveLanes?: boolean;
	emptyText?: string;
	defs?: PropertyDef[];
	chipLimit?: number;
}

export interface PropertyEditorNode {
	t: "propertyEditor";
	defs: PropertyDef[];
	values: Record<string, PropertyValue>;
	onChange?: UiAction;
	readOnly?: boolean;
	/** `panel` (default): saved together; `sidebar`: one row per property, each saved as it changes. */
	layout?: "panel" | "sidebar";
}
export interface MarkdownEditorNode {
	t: "markdownEditor";
	name: string;
	value: string;
	label?: string;
	placeholder?: string;
	maxLength?: number;
	onSave?: UiAction;
	readOnly?: boolean;
	/** `document` (default): rendered, edited in place; `composer`: always an editor, emptied once saved. */
	variant?: "document" | "composer";
	submitText?: string;
}
export interface DiffNode {
	t: "diff";
	ref: string;
	base?: string;
	path?: string;
	annotations?: { path: string; line: number; text: string; tone?: Tone }[];
}
/** The viewer's review of a pull request: a `specReview` on the page takes answers and comments, this sends them. */
export interface ReviewDraftNode {
	t: "reviewDraft";
	/** The pull request's number. */
	id: string;
	sha: string;
	/** The commit the viewer reviewed last, if it was another one. */
	since?: string;
	/** What was said before, oldest first. */
	notes?: SaidNote[];
	comment: UiAction;
	decide: UiAction;
	/** Why the viewer can't approve it, or send it back. */
	noApprove?: string;
	noSendBack?: string;
}
/** A comment or an answer with a place: a file, and the headings above the text. */
export interface ReviewNote {
	kind: "comment" | "answer";
	body: string;
	path?: string;
	headings?: string[];
	/** The open decision that an answer is for. */
	question?: string;
}
export interface SaidNote extends ReviewNote {
	sha: string;
	at: number;
	by?: string;
	agent?: boolean;
}
/** The OpenSpec changes that one commit adds or edits, compared with another's specifications. */
export interface SpecReviewNode {
	t: "specReview";
	/** A read tool that answers with [`SpecReviewRange`]. */
	tool: string;
	args?: Record<string, unknown>;
}
export interface SpecReviewRange {
	title: string;
	state: string;
	/** The branch the head is on. */
	ref: string;
	base: string;
	head: string;
}
export type QueryColumnKind = "text" | "number" | "date" | "person" | "link" | "badge" | "id" | "icon" | "chips";
export type QueryPlace = "lead" | "title" | "aside" | "meta";
export interface QueryColumn {
	key: string;
	title: string;
	kind?: QueryColumnKind;
	/** Where a list row shows the cell. */
	place?: QueryPlace;
	/** Text before the value (`by`; an id's default is `#`). */
	prefix?: string;
	/** A badge's or icon's tone by value. */
	tones?: Record<string, Tone>;
	/** An icon's name by value. */
	icons?: Record<string, string>;
	/** Chips: the field of the tool's result holding the property definitions. */
	defs?: string;
	/** Chips: the most shown. */
	limit?: number;
}
export interface QueryNode {
	t: "query";
	tool: string;
	args?: Record<string, unknown>;
	items: string;
	layout?: "table" | "list";
	columns: QueryColumn[];
	rowHref?: string;
	paginate?: { param: string; next: string };
	empty?: string;
}
export interface PersonRef { account?: string; did?: string }
export interface TimelineNode {
	t: "timeline";
	items: {
		time: number;
		actor?: PersonRef;
		text: string;
		body?: UiNode;
		tone?: Tone;
		icon?: string;
		/** `comment`: the actor's words, `body` in a bubble under who and when. */
		variant?: "event" | "comment";
	}[];
}
export interface FilterBarNode {
	t: "filterBar";
	filters: {
		name: string;
		label?: string;
		kind: "select" | "text" | "toggle";
		options?: (Option & { count?: number })[];
		value?: string | boolean | null;
		placeholder?: string;
		variant?: "segmented" | "dropdown";
	}[];
	refresh?: boolean;
	end?: UiNode[];
}
export interface NavNode {
	t: "nav";
	label?: string;
	items: { text: string; href: string; icon?: string; note?: string; current?: boolean }[];
}

export interface SplitNode { t: "split"; main: UiNode[]; aside?: UiNode[] }
export interface ComposeField { name: string; placeholder?: string; maxLength?: number }
export interface ComposeNode {
	t: "compose";
	title: ComposeField;
	body?: ComposeField;
	defs?: PropertyDef[];
	values?: Record<string, PropertyValue>;
	submit: { text: string; action: UiAction };
	/** Labels a toggle that keeps the composer open and empty after a submit. */
	more?: string;
}

export interface DecisionStatusDef { value: string; label: string; tone?: Tone }
export interface AccessChangesNode {
	t: "accessChanges";
	ref: string;
	base: string;
}
export interface DecisionLogNode {
	t: "decisionLog";
	title: string;
	/** Repository-relative directories; the first that exists holds the records. */
	paths: string[];
	statuses: DecisionStatusDef[];
	requireOwner?: boolean;
	/** The record shown: its number or file name without `.md`. */
	selected?: string;
}

export type UiNode =
	| StackNode
	| RowNode
	| GridNode
	| CardNode
	| SectionNode
	| DividerNode
	| HeadingNode
	| TextNode
	| LabelNode
	| BadgeNode
	| EmptyNode
	| MarkdownNode
	| CodeNode
	| LinkNode
	| PersonNode
	| StatNode
	| KvNode
	| AlertNode
	| TableNode
	| ListNode
	| ButtonNode
	| FormNode
	| InputNode
	| TextareaNode
	| SelectNode
	| CheckboxNode
	| { t: "markdownLibrary"; title: string; collections: MarkdownCollection[]; outline?: MarkdownOutline; projects?: string }
	| BoardNode
	| PropertyEditorNode
	| MarkdownEditorNode
	| DiffNode
	| QueryNode
	| TimelineNode
	| FilterBarNode
	| NavNode
	| SplitNode
	| ComposeNode
	| DecisionLogNode
	| AccessChangesNode
	| SpecReviewNode
	| ReviewDraftNode;

export type NodeType = UiNode["t"];
export type NodeOf<T extends NodeType> = Extract<UiNode, { t: T }>;

/**
 * Every node type, in the schema's order. `satisfies` makes the compiler refuse a type that
 * is not a node, and the record below refuses a node missing here.
 */
const NODE_TYPE_SET = {
	stack: 1,
	row: 1,
	grid: 1,
	card: 1,
	section: 1,
	divider: 1,
	heading: 1,
	text: 1,
	label: 1,
	badge: 1,
	empty: 1,
	markdown: 1,
	code: 1,
	link: 1,
	person: 1,
	stat: 1,
	kv: 1,
	alert: 1,
	table: 1,
	list: 1,
	button: 1,
	form: 1,
	input: 1,
	textarea: 1,
	select: 1,
	checkbox: 1,
	markdownLibrary: 1,
	board: 1,
	propertyEditor: 1,
	markdownEditor: 1,
	diff: 1,
	query: 1,
	timeline: 1,
	filterBar: 1,
	nav: 1,
	split: 1,
	compose: 1,
	decisionLog: 1,
	accessChanges: 1,
	specReview: 1,
	reviewDraft: 1,
} satisfies Record<NodeType, 1>;
export const NODE_TYPES = Object.keys(NODE_TYPE_SET) as NodeType[];

/** The fields a form's controls submit. */
export const FIELD_TYPES = ["input", "textarea", "select", "checkbox"] as const;

/** A document a render returns. */
export interface UiDocument {
	v: 2;
	root: UiNode;
	/** Event types (patterns) after which the contribution is rendered again. */
	refreshOn?: string[];
}

/** What an action returns. */
export interface ActionResult {
	v: 2;
	toast?: { tone: Tone; text: string };
	/** A forge path, or a path relative to the extension's base page, to go to. */
	navigate?: string;
	/** A document that replaces the contribution the action came from. */
	render?: UiDocument;
	/** Contribution ids (pages and slot entries) of the same extension to render again. */
	invalidate?: string[];
}

/** Whether a value is a node rather than a plain cell. */
export const isNode = (value: unknown): value is UiNode =>
	typeof value === "object" && value !== null && typeof (value as { t?: unknown }).t === "string";

/** Whether `value` is one of the frozen tones. */
export const isTone = (value: unknown): value is Tone => TONES.includes(value as Tone);
