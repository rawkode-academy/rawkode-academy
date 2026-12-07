<script setup lang="ts">
/**
 * Sett, Tartan's design system, on one page: its foundations (colour, type, space, radius,
 * elevation, motion) and every component in src/components/ds, live, in the current theme.
 * Open to anyone, so it works without a forge (`/-/design`).
 */
import { computed, ref } from "vue";
import { css } from "styled-system/css";
import { button, chip } from "styled-system/recipes";
import {
	Alert,
	Avatar,
	Badge,
	Button,
	Card,
	Checkbox,
	Combobox,
	DataTable,
	Dialog,
	EmptyState,
	Field,
	Icon,
	IconButton,
	InlineEdit,
	Input,
	Kbd,
	MarkdownEditor,
	Menu,
	MenuItem,
	MenuLabel,
	MenuSeparator,
	PalettePicker,
	Picker,
	Tartan,
	Popover,
	RadioGroup,
	Select,
	Skeleton,
	Spinner,
	Switch,
	Tabs,
	Textarea,
	Tooltip,
	notify,
	type Column,
	type MenuEntry,
	type Option,
} from "../components/ds";
import { LABEL_HUES } from "../lib/hue.ts";
import { settings } from "../lib/settings.ts";

const SECTIONS = [
	["foundations", "Foundations"],
	["actions", "Actions"],
	["forms", "Forms"],
	["pickers", "Pickers"],
	["overlays", "Overlays"],
	["navigation", "Navigation"],
	["data", "Data display"],
	["feedback", "Feedback"],
	["writing", "Writing"],
] as const;

// Foundations
const SURFACES = ["bg.canvas", "bg.surface", "bg.subtle", "bg.muted", "bg.raised", "bg.lane"];
const TEXT = ["fg.default", "fg.muted", "fg.subtle"];
const SEMANTIC = ["accent", "success", "info", "warning", "danger", "closed"];
const TYPE = [
	["3xl", "24 / 32", "Page titles"],
	["2xl", "20 / 28", "Section titles"],
	["xl", "16 / 24", "Dialog titles, lead text"],
	["lg", "14 / 20", "Card titles"],
	["md", "13 / 20", "Body: the default"],
	["sm", "12 / 16", "Help, metadata"],
	["xs", "11 / 16", "Badges, eyebrows"],
] as const;
const SPACE = ["1", "2", "3", "4", "6", "8", "12", "16"];
const RADII = ["sm", "md", "lg", "xl", "full"];
const SHADOWS = ["xs", "sm", "md", "overlay", "dialog"];
const varName = (token: string) => `var(--colors-${token.replace(/\./g, "-")})`;

// Forms
const title = ref("Board drag loses the card's position on Safari");
const email = ref("");
const body = ref("The card snaps back to **Todo** after dropping it in _In progress_.\n\n- Safari 19.2\n- macOS 16");
const notes = ref("");
const agree = ref<boolean | "indeterminate">(true);
const partial = ref<boolean | "indeterminate">("indeterminate");
const notifyMe = ref(true);
const visibility = ref("internal");
const VISIBILITY: Option[] = [
	{ value: "public", label: "Public", description: "Anyone can read it" },
	{ value: "internal", label: "Internal", description: "Everyone in the org can read it" },
	{ value: "private", label: "Private", description: "Only people you add" },
];
const titleError = computed(() => (title.value.trim() ? null : "A title is required"));

// Pickers
const STATUS: Option[] = [
	{ value: "triage", label: "Triage", hue: "slate", group: "Open" },
	{ value: "todo", label: "Todo", hue: "woad", group: "Open" },
	{ value: "doing", label: "In progress", hue: "ochre", group: "Open" },
	{ value: "review", label: "In review", hue: "heather", group: "Open" },
	{ value: "done", label: "Done", hue: "loden", group: "Closed" },
	{ value: "wontfix", label: "Won't fix", hue: "madder", group: "Closed" },
];
const PEOPLE: Option[] = [
	{ value: "rawkode", label: "David Flanagan", description: "@rawkode", avatar: { name: "David Flanagan" } },
	{ value: "ada", label: "Ada Lovelace", description: "@ada", avatar: { name: "Ada Lovelace" } },
	{ value: "grace", label: "Grace Hopper", description: "@grace", avatar: { name: "Grace Hopper" } },
	{ value: "linus", label: "Linus Torvalds", description: "@linus", avatar: { name: "Linus Torvalds" } },
	{ value: "margaret", label: "Margaret Hamilton", description: "@margaret", avatar: { name: "Margaret Hamilton" } },
];
const labelOptions = ref<Option[]>([
	{ value: "bug", label: "bug", hue: "madder" },
	{ value: "enhancement", label: "enhancement", hue: "loden" },
	{ value: "docs", label: "docs", hue: "woad" },
	{ value: "jj", label: "jj", hue: "heather" },
	{ value: "web", label: "web", hue: "ochre" },
	{ value: "good-first-issue", label: "good first issue", hue: "moss" },
]);
const status = ref<string | undefined>("doing");
const assignees = ref<string[]>(["rawkode", "ada"]);
const labels = ref<string[]>(["bug", "web"]);
const owner = ref<string | undefined>();
const priority = ref<string | undefined>("p2");
const PRIORITY: Option[] = [
	{ value: "p0", label: "Urgent", icon: "alert" },
	{ value: "p1", label: "High", icon: "arrow-up" },
	{ value: "p2", label: "Medium", icon: "minus" },
	{ value: "p3", label: "Low", icon: "arrow-down" },
];
const createLabel = (text: string) => {
	const value = text.toLowerCase().replace(/\s+/g, "-");
	labelOptions.value.push({ value, label: text, hue: LABEL_HUES[labelOptions.value.length % LABEL_HUES.length] });
	labels.value = [...labels.value, value];
};

// Overlays
const dialogOpen = ref(false);
const sheetOpen = ref(false);
const confirmOpen = ref(false);
const newTitle = ref("");
const newBody = ref("");
const MENU: MenuEntry[] = [
	{ kind: "label", label: "Issue" },
	{ label: "Edit", icon: "pencil", shortcut: ["E"], onSelect: () => notify("Editing") },
	{ label: "Copy link", icon: "link", shortcut: ["Mod", "Shift", "C"], onSelect: () => notify("Link copied", "success") },
	{ label: "Move to board", icon: "board" },
	{ kind: "separator" },
	{ label: "Close issue", icon: "issue-closed" },
	{ label: "Delete", icon: "trash", danger: true, onSelect: () => (confirmOpen.value = true) },
];

// Navigation
const tab = ref("overview");

// Data
interface IssueRow extends Record<string, unknown> {
	id: number;
	title: string;
	status: string;
	assignee: string;
	updated: string;
	comments: number;
}
const ROWS: IssueRow[] = [
	{ id: 42, title: "Board drag loses the card's position on Safari", status: "doing", assignee: "David Flanagan", updated: "2026-12-07", comments: 4 },
	{ id: 41, title: "Show JJ conflicts in the change view", status: "review", assignee: "Ada Lovelace", updated: "2026-12-06", comments: 12 },
	{ id: 39, title: "Inbox counts notifications twice after sign-in", status: "todo", assignee: "Grace Hopper", updated: "2026-12-05", comments: 1 },
	{ id: 37, title: "Document the extension slot catalogue", status: "done", assignee: "Margaret Hamilton", updated: "2026-12-02", comments: 7 },
];
const COLUMNS: Column<IssueRow>[] = [
	{ key: "id", label: "#", sortable: true, numeric: true, width: "4.5rem" },
	{ key: "title", label: "Title", sortable: true },
	{ key: "status", label: "Status", sortable: true, width: "9rem" },
	{ key: "assignee", label: "Assignee", sortable: true, hideBelow: "md", width: "13rem" },
	{ key: "comments", label: "Comments", sortable: true, numeric: true, hideBelow: "sm", width: "7rem" },
];
const statusOf = (value: string) => STATUS.find((s) => s.value === value)!;
const selectedRow = ref<number>();

const jump = (id: string) => document.getElementById(id)?.scrollIntoView({ behavior: "smooth" });
const loading = ref(false);
const pretend = () => {
	loading.value = true;
	setTimeout(() => (loading.value = false), 1600);
};

const styles = {
	page: css({ display: "grid", gridTemplateColumns: { base: "minmax(0, 1fr)", xl: "12rem minmax(0, 1fr)" }, gap: "10", alignItems: "start" }),
	toc: css({ display: { base: "none", xl: "flex" }, flexDirection: "column", gap: "0.5", position: "sticky", top: "20", "& a": { px: "2", py: "1", borderRadius: "md", color: "fg.muted", _hover: { bg: "bg.subtle", color: "fg.default" }, focusRing: "outside" } }),
	hero: css({ display: "flex", flexWrap: "wrap", alignItems: "flex-end", justifyContent: "space-between", gap: "4", pb: "6", mb: "2", borderBottomWidth: "1px", borderColor: "border.default" }),
	eyebrow: css({ fontSize: "xs", fontWeight: "semibold", letterSpacing: "0.08em", textTransform: "uppercase", color: "accent.fg" }),
	h1: css({ fontSize: "3xl", fontWeight: "semibold", letterSpacing: "-0.02em" }),
	lead: css({ color: "fg.muted", maxW: "2xl", mt: "1", fontSize: "lg" }),
	section: css({ pt: "10", scrollMarginTop: "16" }),
	h2: css({ fontSize: "2xl", fontWeight: "semibold", letterSpacing: "-0.01em", mb: "1" }),
	sectionLead: css({ color: "fg.muted", mb: "5", maxW: "3xl" }),
	h3: css({ fontSize: "sm", fontWeight: "semibold", color: "fg.muted", textTransform: "uppercase", letterSpacing: "0.06em", mb: "3" }),
	grid: css({ display: "grid", gridTemplateColumns: { base: "minmax(0, 1fr)", lg: "repeat(2, minmax(0, 1fr))" }, gap: "4" }),
	grid3: css({ display: "grid", gridTemplateColumns: { base: "minmax(0, 1fr)", md: "repeat(2, minmax(0, 1fr))", "2xl": "repeat(3, minmax(0, 1fr))" }, gap: "4" }),
	row: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "2" }),
	stack: css({ display: "grid", gap: "4" }),
	swatches: css({ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(8.5rem, 1fr))", gap: "2" }),
	swatch: css({ borderWidth: "1px", borderColor: "border.default", borderRadius: "lg", overflow: "hidden", bg: "bg.surface" }),
	chipSwatch: css({ h: "12" }),
	swatchName: css({ px: "2", py: "1.5", fontSize: "xs", fontFamily: "mono", color: "fg.muted" }),
	typeRow: css({ display: "grid", gridTemplateColumns: { base: "3rem 1fr", md: "3rem 5rem 1fr 12rem" }, gap: "3", alignItems: "baseline", py: "2", borderBottomWidth: "1px", borderColor: "border.default", _last: { borderBottom: "none" } }),
	mono: css({ fontFamily: "mono", fontSize: "xs", color: "fg.subtle" }),
	hideMd: css({ display: { base: "none", md: "block" } }),
	bar: css({ h: "3", bg: "accent.solid", borderRadius: "sm" }),
	box: css({ w: "16", h: "16", bg: "bg.surface", borderWidth: "1px", borderColor: "border.default", display: "grid", placeItems: "center", fontSize: "xs", color: "fg.muted", fontFamily: "mono" }),
	hueRow: css({ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(7rem, 1fr))", gap: "2" }),
	property: css({ display: "grid", gridTemplateColumns: "7rem minmax(0, 1fr)", alignItems: "center", gap: "2", fontSize: "md", "& > span:nth-child(odd)": { color: "fg.muted" } }),
	issueTitle: css({ fontSize: "2xl", fontWeight: "semibold", letterSpacing: "-0.01em" }),
	cellTitle: css({ fontWeight: "medium" }),
	muted: css({ color: "fg.muted" }),
	formActions: css({ display: "flex", justifyContent: "flex-end", gap: "2", flexWrap: "wrap" }),
};
</script>

<template>
	<div :class="styles.page">
		<nav :class="styles.toc" aria-label="Design system sections">
			<a v-for="[id, label] in SECTIONS" :key="id" :href="`#${id}`" @click.prevent="jump(id)">{{ label }}</a>
		</nav>
		<div>
			<Tartan :class="css({ h: '28', borderRadius: 'xl', mb: '6', borderWidth: '1px', borderColor: 'border.default' })" />
			<header :class="styles.hero">
				<div>
					<div :class="styles.eyebrow">Sett · Tartan's design system</div>
					<h1 :class="styles.h1">Components and foundations</h1>
					<p :class="styles.lead">
						Warm stone neutrals, a loden accent and a tartan's dyes for status. Every component is keyboard
						reachable, labelled for screen readers and drawn in light and dark.
					</p>
				</div>
				<div :class="styles.row" role="group" aria-label="Theme">
					<button
						v-for="t in (['light', 'dark', 'system'] as const)"
						:key="t"
						type="button"
						:class="chip({ interactive: true, size: 'md' })"
						:aria-pressed="settings.theme === t"
						@click="settings.theme = t"
					>
						<Icon :name="t === 'light' ? 'sun' : t === 'dark' ? 'moon' : 'monitor'" :size="14" /> {{ t[0]!.toUpperCase() + t.slice(1) }}
					</button>
				</div>
			</header>

			<section :class="styles.section" style="padding-top: 1.5rem">
				<h2 :class="styles.h2">Palette</h2>
				<p :class="styles.sectionLead">Every token follows the palette. Rosé Pine is the default; each has a light and a dark mode.</p>
				<PalettePicker v-model="settings.palette" />
			</section>

			<!-- Foundations -->
			<section id="foundations" :class="styles.section">
				<h2 :class="styles.h2">Foundations</h2>
				<p :class="styles.sectionLead">
					Tokens are CSS custom properties (<code>--colors-fg-default</code>, <code>--colors-accent-solid</code>), so extension UI themes with
					the forge. Use semantic tokens, never raw colours.
				</p>
				<div :class="styles.stack">
					<Card title="Surfaces and text">
						<div :class="styles.swatches">
							<div v-for="t in [...SURFACES, ...TEXT, 'border.default', 'border.strong']" :key="t" :class="styles.swatch">
								<div :class="styles.chipSwatch" :style="{ background: varName(t) }" />
								<div :class="styles.swatchName">{{ t }}</div>
							</div>
						</div>
					</Card>
					<Card title="Semantic colours">
						<div :class="styles.swatches">
							<template v-for="s in SEMANTIC" :key="s">
								<div :class="styles.swatch">
									<div :class="styles.chipSwatch" :style="{ background: varName(s === 'closed' ? 'closed' : `${s}.solid`) }" />
									<div :class="styles.swatchName">{{ s }}.solid</div>
								</div>
								<div :class="styles.swatch">
									<div :class="styles.chipSwatch" :style="{ background: varName(`${s}.subtle`), color: varName(`${s}.fg`), display: 'grid', placeItems: 'center', fontWeight: 600 }">Aa</div>
									<div :class="styles.swatchName">{{ s }}.subtle / fg</div>
								</div>
							</template>
						</div>
					</Card>
					<Card title="Label hues">
						<div :class="styles.hueRow">
							<span v-for="h in LABEL_HUES" :key="h" :class="chip({ hue: h, size: 'md' })"><span :style="{ width: '8px', height: '8px', borderRadius: '9999px', background: `var(--colors-label-${h}-solid)` }" />{{ h }}</span>
						</div>
					</Card>
					<Card title="Type scale">
						<div v-for="[size, metrics, use] in TYPE" :key="size" :class="styles.typeRow">
							<span :class="styles.mono">{{ size }}</span>
							<span :class="[styles.mono, styles.hideMd]">{{ metrics }}</span>
							<span :style="{ fontSize: `var(--font-sizes-${size})`, lineHeight: metrics.split(' / ')[1] + 'px' }">Woven in Loden and Madder</span>
							<span :class="[styles.muted, styles.hideMd]">{{ use }}</span>
						</div>
						<div :class="styles.typeRow">
							<span :class="styles.mono">mono</span>
							<span :class="[styles.mono, styles.hideMd]">12 / 16</span>
							<code :class="css({ fontSize: 'sm' })">jj new -m "fix drag"</code>
							<span :class="[styles.muted, styles.hideMd]">Ids, code, commands</span>
						</div>
					</Card>
					<div :class="styles.grid">
						<Card title="Spacing (4px grid)">
							<div :class="css({ display: 'grid', gap: '2' })">
								<div v-for="s in SPACE" :key="s" :class="css({ display: 'grid', gridTemplateColumns: '2.5rem 1fr', alignItems: 'center', gap: '3' })">
									<span :class="styles.mono">{{ s }}</span>
									<div :class="styles.bar" :style="{ width: `var(--spacing-${s})` }" />
								</div>
							</div>
						</Card>
						<Card title="Radius and elevation">
							<div :class="[styles.row, css({ gap: '4' })]">
								<div v-for="r in RADII" :key="r" :class="styles.box" :style="{ borderRadius: `var(--radii-${r})` }">{{ r }}</div>
							</div>
							<div :class="[styles.row, css({ gap: '4', mt: '5' })]">
								<div v-for="s in SHADOWS" :key="s" :class="styles.box" :style="{ boxShadow: `var(--shadows-${s})`, borderRadius: 'var(--radii-lg)' }">{{ s }}</div>
							</div>
							<p :class="[styles.muted, css({ mt: '4', fontSize: 'sm' })]">
								Motion: <code>fast</code> 100ms for hovers, <code>normal</code> 160ms for things that open, <code>slow</code> 240ms for sheets.
								All of it stops when the system asks for reduced motion.
							</p>
						</Card>
					</div>
				</div>
			</section>

			<!-- Actions -->
			<section id="actions" :class="styles.section">
				<h2 :class="styles.h2">Actions</h2>
				<p :class="styles.sectionLead">One solid button per view for its main action. Icon buttons always carry a label, shown as a tooltip.</p>
				<Card>
					<div :class="styles.stack">
						<div :class="styles.row">
							<Button variant="solid" icon="plus">New issue</Button>
							<Button>Outline</Button>
							<Button variant="subtle">Subtle</Button>
							<Button variant="ghost">Ghost</Button>
							<Button variant="danger" icon="trash">Delete</Button>
							<Button variant="dangerSolid">Delete forever</Button>
							<Button variant="link">Link</Button>
						</div>
						<div :class="styles.row">
							<Button variant="solid" size="lg">Large</Button>
							<Button variant="solid">Medium</Button>
							<Button variant="solid" size="sm">Small</Button>
							<Button variant="solid" size="xs">Extra small</Button>
							<Button variant="solid" :loading="loading" @click="pretend">{{ loading ? "Saving" : "Save" }}</Button>
							<Button disabled>Disabled</Button>
							<Button icon-end="chevron-down">With menu</Button>
						</div>
						<div :class="styles.row">
							<IconButton icon="pencil" label="Edit" :shortcut="['E']" />
							<IconButton icon="copy" label="Copy link" variant="outline" />
							<IconButton icon="more" label="More actions" variant="outline" />
							<IconButton icon="bold" label="Bold" :pressed="true" variant="ghost" />
							<IconButton icon="refresh" label="Refresh" :loading="loading" />
							<span :class="styles.muted">Shortcut:</span> <Kbd :keys="['Mod', 'K']" />
						</div>
					</div>
				</Card>
			</section>

			<!-- Forms -->
			<section id="forms" :class="styles.section">
				<h2 :class="styles.h2">Forms</h2>
				<p :class="styles.sectionLead">
					Field wires a label, help and error to any control. Errors show once a person has touched a field, never on load.
				</p>
				<div :class="styles.grid">
					<Card title="Text">
						<div :class="styles.stack">
							<Field v-slot="f" label="Title" required :error="titleError" :count="title.length" :max="256">
								<Input v-model="title" v-bind="f" :maxlength="256" />
							</Field>
							<Field v-slot="f" label="Email" help="Where the forge sends notifications." optional>
								<Input v-model="email" v-bind="f" type="email" icon="inbox" placeholder="you@example.com" />
							</Field>
							<Field v-slot="f" label="Search">
								<Input v-bind="f" type="search" icon="search" placeholder="Search issues" size="sm">
									<template #end><Kbd :keys="['/']" /></template>
								</Input>
							</Field>
							<Field v-slot="f" label="Notes" help="Grows as you type.">
								<Textarea v-model="notes" v-bind="f" placeholder="Anything else?" />
							</Field>
						</div>
					</Card>
					<Card title="Choices">
						<div :class="styles.stack">
							<Field v-slot="f" label="Visibility">
								<Select v-model="visibility" v-bind="f" :options="VISIBILITY" />
							</Field>
							<RadioGroup v-model="visibility" :options="VISIBILITY" label="Visibility" />
							<Checkbox v-model="agree" label="Sign every change" description="Pushes without a signature are refused." />
							<Checkbox v-model="partial" label="Some repositories selected" />
							<Checkbox :model-value="false" label="Disabled" disabled />
							<Switch v-model="notifyMe" label="Email me about mentions" description="Takes effect at once." />
						</div>
					</Card>
				</div>
			</section>

			<!-- Pickers -->
			<section id="pickers" :class="styles.section">
				<h2 :class="styles.h2">Pickers</h2>
				<p :class="styles.sectionLead">
					Combobox searches a long list inside a form; Picker opens a searchable list from a button, as an issue's properties do. Options carry a hue dot, an avatar or an icon.
				</p>
				<div :class="styles.grid">
					<Card title="Combobox">
						<div :class="styles.stack">
							<Field v-slot="f" label="Owner">
								<Combobox v-model="owner" v-bind="f" :options="PEOPLE" placeholder="Search people" />
							</Field>
							<Field v-slot="f" label="Assignees" help="Backspace removes the last one.">
								<Combobox v-model="assignees" v-bind="f" :options="PEOPLE" multiple placeholder="Add people" />
							</Field>
							<Field v-slot="f" label="Labels" help="Type a new name to create a label.">
								<Combobox v-model="labels" v-bind="f" :options="labelOptions" multiple creatable placeholder="Add labels" @create="createLabel" />
							</Field>
						</div>
					</Card>
					<Card title="Properties">
						<div :class="styles.property">
							<span>Status</span>
							<Picker v-model="status" :options="STATUS" label="Status" />
							<span>Priority</span>
							<Picker v-model="priority" :options="PRIORITY" label="Priority" />
							<span>Assignees</span>
							<Picker v-model="assignees" :options="PEOPLE" label="Assignees" multiple placeholder="Nobody" />
							<span>Labels</span>
							<Picker v-model="labels" :options="labelOptions" label="Labels" multiple creatable @create="createLabel">
								<template #trigger="{ selected }">
									<button type="button" :class="[button({ variant: 'ghost', size: 'sm' }), css({ justifyContent: 'flex-start', flexWrap: 'wrap', h: 'auto', minH: '8', py: '1' })]" aria-label="Labels">
										<span v-for="s in selected" :key="s.value" :class="chip({ hue: s.hue })">{{ s.label }}</span>
										<span v-if="!selected.length" :class="styles.muted">None</span>
										<Icon name="plus" :size="12" />
									</button>
								</template>
							</Picker>
						</div>
					</Card>
				</div>
			</section>

			<!-- Overlays -->
			<section id="overlays" :class="styles.section">
				<h2 :class="styles.h2">Overlays</h2>
				<p :class="styles.sectionLead">
					Dialogs trap focus and return it on close; on a phone they rise from the bottom. Menus and popovers close on Escape or a click outside.
				</p>
				<Card>
					<div :class="styles.row">
						<Dialog v-model:open="dialogOpen" title="New issue" description="In rawkode/tartan-rs" size="lg" persistent>
							<template #trigger><Button variant="solid" icon="plus">New issue</Button></template>
							<div :class="styles.stack">
								<Field v-slot="f" label="Title" required>
									<Input v-model="newTitle" v-bind="f" placeholder="What needs doing?" autofocus />
								</Field>
								<Field v-slot="f" label="Description">
									<MarkdownEditor v-model="newBody" v-bind="f" :rows="6" @submit="dialogOpen = false" />
								</Field>
								<div :class="styles.row">
									<Picker v-model="status" :options="STATUS" label="Status" />
									<Picker v-model="assignees" :options="PEOPLE" label="Assignees" multiple placeholder="Assign" />
									<Picker v-model="labels" :options="labelOptions" label="Labels" multiple placeholder="Labels" />
								</div>
							</div>
							<template #footer="{ close }">
								<span :class="[styles.muted, css({ mr: 'auto', fontSize: 'sm', display: 'inline-flex', gap: '1', alignItems: 'center' })]"><Kbd :keys="['Mod', 'Enter']" /> to create</span>
								<Button @click="close">Cancel</Button>
								<Button variant="solid" :disabled="!newTitle.trim()" @click="close(); notify(`Created “${newTitle}”`, 'success', { action: { label: 'View', run: () => {} } })">Create issue</Button>
							</template>
						</Dialog>
						<Dialog v-model:open="sheetOpen" title="Issue #42" placement="right" size="lg">
							<template #trigger><Button icon="external">Open side sheet</Button></template>
							<div :class="styles.stack">
								<InlineEdit v-model="title" as="h1" label="Title" required :class="styles.issueTitle" />
								<div :class="styles.property">
									<span>Status</span><Picker v-model="status" :options="STATUS" label="Status" />
									<span>Assignees</span><Picker v-model="assignees" :options="PEOPLE" label="Assignees" multiple />
								</div>
								<MarkdownEditor v-model="body" label="Description" />
							</div>
						</Dialog>
						<Dialog v-model:open="confirmOpen" title="Delete issue #42?" description="Its comments and history go too. This cannot be undone." size="sm">
							<template #footer="{ close }">
								<Button @click="close">Keep it</Button>
								<Button variant="dangerSolid" @click="close(); notify('Deleted issue #42', 'danger')">Delete issue</Button>
							</template>
						</Dialog>
						<Menu :items="MENU" label="Issue actions">
							<template #trigger><Button icon-end="chevron-down">Actions</Button></template>
						</Menu>
						<Menu label="Sort">
							<template #trigger><IconButton icon="filter" label="Sort" variant="outline" /></template>
							<MenuLabel>Sort by</MenuLabel>
							<MenuItem :checked="true">Recently updated</MenuItem>
							<MenuItem :checked="false">Newest</MenuItem>
							<MenuItem :checked="false">Most commented</MenuItem>
							<MenuSeparator />
							<MenuItem icon="refresh">Reset</MenuItem>
						</Menu>
						<Popover title="Filter" width="18rem">
							<template #trigger><Button icon="filter">Filter</Button></template>
							<div :class="styles.stack">
								<Checkbox :model-value="true" label="Open" />
								<Checkbox :model-value="false" label="Closed" />
								<Switch :model-value="true" label="Only mine" />
							</div>
						</Popover>
						<Tooltip content="Tooltips name a control; they never hold the only copy of something.">
							<Button variant="ghost" icon="info">Hover me</Button>
						</Tooltip>
						<Button @click="notify('Saved the board', 'success')">Toast</Button>
						<Button @click="notify('Could not reach the forge', 'danger', { title: 'Push failed' })">Error toast</Button>
					</div>
				</Card>
			</section>

			<!-- Navigation -->
			<section id="navigation" :class="styles.section">
				<h2 :class="styles.h2">Navigation</h2>
				<p :class="styles.sectionLead">Tabs switch panels in place; arrow keys move between them. The current tab carries the sett stripe.</p>
				<Card>
					<Tabs
						v-model="tab"
						label="Repository"
						:items="[
							{ value: 'overview', label: 'Overview', icon: 'repo' },
							{ value: 'issues', label: 'Issues', icon: 'issue-open', count: 12 },
							{ value: 'changes', label: 'Changes', icon: 'change', count: 128 },
							{ value: 'settings', label: 'Settings', icon: 'settings' },
						]"
					>
						<template #overview><p :class="styles.muted">The README and recent changes.</p></template>
						<template #issues><p :class="styles.muted">Twelve open issues.</p></template>
						<template #changes><p :class="styles.muted">JJ changes, newest first.</p></template>
						<template #settings><p :class="styles.muted">From tartan.cue.</p></template>
					</Tabs>
				</Card>
			</section>

			<!-- Data -->
			<section id="data" :class="styles.section">
				<h2 :class="styles.h2">Data display</h2>
				<p :class="styles.sectionLead">Tables sort by any column marked sortable and drop less important columns on narrow screens.</p>
				<div :class="styles.stack">
					<DataTable :columns="COLUMNS" :rows="ROWS" row-key="id" interactive :selected="selectedRow" caption="Four of twelve open issues" @select="(r) => (selectedRow = r.id)">
						<template #cell-id="{ value }"><span :class="styles.mono">#{{ value }}</span></template>
						<template #cell-title="{ value }"><span :class="styles.cellTitle">{{ value }}</span></template>
						<template #cell-status="{ value }"><Badge :hue="statusOf(String(value)).hue" dot>{{ statusOf(String(value)).label }}</Badge></template>
						<template #cell-assignee="{ value }">
							<span :class="styles.row"><Avatar :name="String(value)" size="sm" /> {{ value }}</span>
						</template>
					</DataTable>
					<div :class="styles.grid">
						<Card title="Badges">
							<div :class="styles.stack">
								<div :class="styles.row">
									<Badge>neutral</Badge><Badge tone="muted">muted</Badge><Badge tone="accent">accent</Badge>
									<Badge tone="info">info</Badge><Badge tone="success" icon="check">signed</Badge>
									<Badge tone="warning">warning</Badge><Badge tone="danger" icon="alert">conflict</Badge>
								</div>
								<div :class="styles.row">
									<Badge v-for="h in LABEL_HUES" :key="h" :hue="h" dot>{{ h }}</Badge>
								</div>
							</div>
						</Card>
						<Card title="Avatars">
							<div :class="styles.stack">
								<div :class="styles.row">
									<Avatar name="David Flanagan" size="xl" label />
									<Avatar name="Ada Lovelace" size="lg" label />
									<Avatar name="Grace Hopper" size="md" label />
									<Avatar name="Linus Torvalds" size="sm" label />
									<Avatar name="Margaret Hamilton" size="xs" label />
									<Avatar name="rawkode-academy" shape="square" size="lg" label />
								</div>
								<div :class="styles.row">
									<span :class="css({ display: 'flex', '& > *': { ml: '-2', boxShadow: '0 0 0 2px var(--colors-bg-surface)' }, pl: '2' })">
										<Avatar v-for="p in PEOPLE" :key="p.value" :name="p.label" size="sm" />
									</span>
									<span :class="styles.muted">Five people are watching</span>
								</div>
							</div>
						</Card>
					</div>
				</div>
			</section>

			<!-- Feedback -->
			<section id="feedback" :class="styles.section">
				<h2 :class="styles.h2">Feedback</h2>
				<p :class="styles.sectionLead">Say what is true now and what to do about it. Skeletons keep the layout still while data loads.</p>
				<div :class="styles.grid">
					<div :class="styles.stack">
						<Alert tone="info" title="This repository mirrors github.com/rawkode/tartan-rs">Pushes here are refused; push to the source.</Alert>
						<Alert tone="success" title="Configuration applied">tartan.cue @ 7961d39 is live.</Alert>
						<Alert tone="warning" title="Signing key expires in 6 days">
							Add a new key before then.
							<template #actions><Button size="sm">Add key</Button></template>
						</Alert>
						<Alert tone="danger" title="Could not apply tartan.cue">boards.triage: field not allowed.</Alert>
						<div :class="styles.row"><Spinner size="sm" /><Spinner /><Spinner size="lg" label="Loading" /> <span :class="styles.muted">Spinners, for waits under a few seconds.</span></div>
					</div>
					<div :class="styles.stack">
						<EmptyState icon="issue-open" title="No open issues" description="Issues track work in this repository. Create one, or file them from the command line with tt.">
							<Button variant="solid" icon="plus">New issue</Button>
						</EmptyState>
						<Skeleton :rows="3" />
					</div>
				</div>
			</section>

			<!-- Writing -->
			<section id="writing" :class="styles.section">
				<h2 :class="styles.h2">Writing</h2>
				<p :class="styles.sectionLead">
					The Markdown editor has a toolbar and the usual shortcuts, continues lists on Enter, and turns a URL pasted over text into a link.
					Inline edit makes a title editable in place: Enter saves, Escape restores.
				</p>
				<div :class="styles.grid">
					<Card title="Markdown editor">
						<Field v-slot="f" label="Description" hide-label>
							<MarkdownEditor v-model="body" v-bind="f" :maxlength="65536" label="Description" />
						</Field>
						<div :class="[styles.formActions, css({ mt: '3' })]">
							<Button>Cancel</Button>
							<Button variant="solid">Comment</Button>
						</div>
					</Card>
					<Card title="Inline edit">
						<div :class="styles.stack">
							<InlineEdit v-model="title" as="h1" label="Title" required :class="styles.issueTitle" />
							<p :class="styles.muted">Press the title to edit it.</p>
						</div>
					</Card>
				</div>
			</section>
		</div>
	</div>
</template>
