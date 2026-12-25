<script setup lang="ts">
import { computed, reactive, ref } from "vue";
import {
	Alert, Avatar, Badge, Button, Card, Checkbox, Combobox, CopyButton, Dialog, EmptyState, Field, Icon, IconButton, icons, type IconName, InlineEdit, Input, Item, Kbd, LABEL_HUES,
	Menu, type MenuEntry, notify, type Option, Page, PageTitle, Picker, PlaceBar, Popover, RadioGroup, Section, Select, Skeleton, Spinner, type Status, StatusMark, Switch, Tabs, Textarea, Tooltip, Weave,
} from "@tartan/design-system";
import { css } from "@tartan/design-system/css";
import { token } from "@tartan/design-system/tokens";
import { activity, places, today } from "../data/index.ts";
import { theme } from "../theme.ts";
import Tools from "../Tools.vue";

const side = ref<"main" | "work">("main");
const statuses: [Status, string][] = [
	["open", "Open"], ["draft", "Draft"], ["waiting", "Waiting"], ["running", "Running"], ["passed", "Passed"],
	["failed", "Failed"], ["landed", "Landed"], ["issue", "Issue"], ["closed", "Closed"], ["todo", "To do"],
];
const people: Option[] = [
	{ value: "david", label: "David Flanagan", avatar: { name: "David Flanagan" }, group: "People" },
	{ value: "agent", label: "David’s agent", avatar: { name: "Agent" }, group: "People" },
	{ value: "platform", label: "Platform", avatar: { name: "Platform" }, group: "Groups" },
	{ value: "website", label: "Website", avatar: { name: "Website" }, group: "Groups" },
];
const labels: Option[] = LABEL_HUES.map((hue) => ({ value: hue, label: hue[0]!.toUpperCase() + hue.slice(1), hue }));
const methods: Option[] = [
	{ value: "squash", label: "Squash and merge" },
	{ value: "rebase", label: "Rebase and merge" },
	{ value: "ff", label: "Fast-forward" },
	{ value: "stack", label: "Land the stack", disabled: true },
];
const actions: MenuEntry[] = [
	{ label: "Copy link", icon: "link", shortcut: ["Mod", "L"], onSelect: () => notify("Link copied") },
	{ label: "Move to another project", icon: "move" },
	{ kind: "separator" },
	{ label: "Close it", icon: "x", danger: true, onSelect: () => notify("Closed issue 4", "neutral", { action: { label: "Undo", run: () => notify("Opened it again") } }) },
];
const form = reactive({ name: "", method: "squash", people: ["david"] as string[], reviewer: undefined as string | undefined, label: ["moss"] as string[], about: "", drafts: true, protect: true, who: "everyone", tab: "changes", title: "Press to rename this" });
const nameError = computed(() => (form.name && !/^[a-z0-9-]+$/.test(form.name) ? "Use lower case letters, numbers and hyphens" : null));
const screens = [
	{ title: "Home", to: "/" }, { title: "Repository", to: "/repository" }, { title: "A project inside it", to: "/project" }, { title: "File", to: "/file" },
	{ title: "Pull request", to: "/pull" }, { title: "Issue", to: "/issue" }, { title: "Build", to: "/build" }, { title: "An extension’s page", to: "/extension" },
];
const colours = [
	["Paper", "bg.canvas", "The page"], ["Mist", "bg.work", "The work around it"], ["Ink", "fg.default", "Words"], ["Slate", "fg.muted", "Quieter words"],
	["Loch", "accent.solid", "What you can press, what is open"], ["Heather", "closed.fg", "Folders, what has landed"], ["Moss", "success.fg", "Passed, added"],
	["Gorse", "warning.fg", "Waiting, running"], ["Rowan", "danger.fg", "Failed, removed"], ["Lichen", "bg.selected", "The one you picked"],
] as const;
const sizes = [["3xl", "The name of a page"], ["2xl", "A heading in a README"], ["xl", "The one thing that wants doing"], ["lg", "A README"], ["md", "Everything else"], ["control", "Buttons and fields"], ["sm", "The line under a name"], ["xs", "Badges and keys"]] as const;
const size = (name: (typeof sizes)[number][0]) => ({ fontSize: token.var(`fontSizes.${name}`), lineHeight: "1.3" });
const styles = {
	row: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "2.5" }),
	stack: css({ display: "grid", gap: "4" }),
	two: css({ display: "grid", gridTemplateColumns: { base: "1fr", sm: "1fr 1fr" }, gap: "5" }),
	marks: css({ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(7.5rem, 1fr))", gap: "2" }),
	mark: css({ display: "flex", alignItems: "center", gap: "2" }),
	icons: css({ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(2.25rem, 1fr))", gap: "1" }),
	swatch: css({ display: "flex", alignItems: "center", gap: "3", py: "1.5" }),
	chip: css({ w: "12", h: "8", borderRadius: "md", borderWidth: "1px", borderColor: "border.default", flexShrink: 0 }),
	muted: css({ color: "fg.muted" }),
	name: css({ w: "20", fontWeight: "semibold" }),
};
</script>

<template>
	<Page v-model:side="side" title="Components" main-label="Components" work-label="Foundations">
		<template #place><PlaceBar :steps="places.components" :home="{ label: 'Tartan', to: '/' }" /></template>
		<PageTitle title="Components" summary="Everything a Tartan screen is made of" />

		<Section title="Buttons">
			<div :class="styles.stack">
				<div :class="styles.row"><Button variant="solid">Land it</Button><Button>Add file</Button><Button variant="ghost">Cancel</Button><Button variant="subtle">Filter</Button><Button variant="danger">Close it</Button><Button variant="dangerSolid">Delete for good</Button><Button variant="link">Show 28 more</Button></div>
				<div :class="styles.row"><Button size="lg" variant="solid">Large</Button><Button icon="branch" icon-end="chevron-down">main</Button><Button size="sm">Small</Button><Button size="xs">Smallest</Button><Button loading>Saving</Button><Button disabled>Not yet</Button></div>
				<div :class="styles.row"><IconButton icon="refresh" label="Refresh" /><IconButton icon="bold" label="Bold" :shortcut="['Mod', 'B']" pressed /><IconButton icon="settings" label="Settings" variant="outline" size="md" /><CopyButton value="https://code.rawkode.dev" label="Copy address" /></div>
			</div>
		</Section>

		<Section title="Lists that open">
			<div :class="styles.row">
				<Menu :items="actions"><template #trigger><Button icon-end="chevron-down">Actions</Button></template></Menu>
				<Popover title="Clone"><template #trigger><Button>Popover</Button></template>A panel beside the control that opened it.</Popover>
				<Dialog title="Rename this repository" description="Links to the old name keep working.">
					<template #trigger><Button>Dialog</Button></template>
					<Field v-slot="field" label="Name" help="Lower case letters, numbers and hyphens"><Input v-model="form.name" v-bind="field" /></Field>
					<template #footer="{ close }"><Button @click="close">Cancel</Button><Button variant="solid" @click="close">Rename</Button></template>
				</Dialog>
				<Dialog title="A longer look" placement="right"><template #trigger><Button>Sheet</Button></template>Something to read beside the page, without leaving it.</Dialog>
				<Tooltip content="A hint, never the only place it is said"><Button>Tooltip</Button></Tooltip>
				<Button @click="notify('main passes tartan / test', 'success')">Toast</Button>
			</div>
		</Section>

		<Section title="Fields">
			<div :class="styles.two">
				<Field v-slot="field" label="Name" :error="nameError" help="Lower case letters, numbers and hyphens" required><Input v-model="form.name" v-bind="field" placeholder="kubectl-ditto" /></Field>
				<Field v-slot="field" label="How it lands"><Select v-model="form.method" v-bind="field" :options="methods" /></Field>
				<Field v-slot="field" label="Owner"><Combobox v-model="form.reviewer" v-bind="field" :options="people" placeholder="Find a person or group" /></Field>
				<Field v-slot="field" label="Reviewers" optional><Combobox v-model="form.people" v-bind="field" multiple :options="people" placeholder="Find people" /></Field>
				<Field v-slot="field" label="About" :count="form.about.length" :max="160"><Textarea v-model="form.about" v-bind="field" :maxlength="160" /></Field>
				<div :class="styles.stack">
					<Checkbox v-model="form.drafts" label="Run builds for drafts" description="They use the same minutes" />
					<Switch v-model="form.protect" label="Keep people from pushing to main" />
					<Checkbox model-value="indeterminate" label="Some of them" />
					<Checkbox label="Not yours to change" disabled />
				</div>
				<RadioGroup v-model="form.who" label="Who can read it" :options="[{ value: 'everyone', label: 'Everyone' }, { value: 'members', label: 'Members of rawkode-academy' }, { value: 'you', label: 'Only you' }]" />
				<div :class="styles.stack">
					<div :class="styles.row"><Picker v-model="form.label" multiple label="Labels" :options="labels" /></div>
					<InlineEdit v-model="form.title" label="Title" />
					<RadioGroup v-model="theme" segmented label="Appearance" :options="[{ value: 'system', label: 'Device' }, { value: 'light', label: 'Light' }, { value: 'dark', label: 'Dark' }]" />
				</div>
			</div>
		</Section>

		<Section title="Saying something">
			<div :class="styles.stack">
				<Alert tone="warning" title="main needs tartan / test">It hasn’t run on this commit yet.<template #actions><Button size="sm">Run it</Button></template></Alert>
				<Alert tone="danger" title="This can’t land">Two files changed on main as well.</Alert>
				<Alert tone="success">Landed on main as 51024a6.</Alert>
				<Alert tone="info">Reviews follow the tip of the branch.</Alert>
			</div>
		</Section>

		<Section title="Small things">
			<div :class="styles.stack">
				<div :class="styles.row"><Badge>76</Badge><Badge tone="muted">Draft</Badge><Badge tone="success">Passed</Badge><Badge tone="warning">Waiting</Badge><Badge tone="danger">Failed</Badge><Badge tone="info" dot>New</Badge></div>
				<div :class="styles.row"><Badge v-for="l in labels" :key="l.value" :hue="l.hue">{{ l.label }}</Badge></div>
				<div :class="styles.row"><Avatar name="David Flanagan" plain /><Avatar name="Platform" /><Avatar name="Website" shape="square" /><Spinner label="Loading" /><Kbd :keys="['Mod', 'K']" /></div>
			</div>
		</Section>

		<Section title="One at a time">
			<Tabs v-model="form.tab" label="Pull request" :items="[{ value: 'changes', label: 'Changes', count: 20 }, { value: 'commits', label: 'Commits', count: 3 }, { value: 'old', label: 'Older versions', disabled: true }]">
				<template #changes>20 files, 815 lines added.</template>
				<template #commits>Three commits, the last 4 hours ago.</template>
			</Tabs>
		</Section>

		<Section title="Nothing here, and not yet here">
			<div :class="styles.two">
				<EmptyState icon="tag" title="No releases yet" description="Push a version tag, such as 1.2.0, to make the first."><Button>Draft one</Button></EmptyState>
				<Skeleton :rows="3" />
			</div>
		</Section>

		<Section title="A block apart"><Card title="Delete this repository">Its code, issues and builds go with it, and there is no getting them back.<template #footer><Button variant="danger">Delete it</Button></template></Card></Section>

		<template #tools><Tools /></template>
		<template #work>
			<Section title="Screens made of these" :count="screens.length"><Item v-for="s in screens" :key="s.to" size="sm" :title="s.title" :to="s.to" /></Section>
			<Section title="Colour">
				<div v-for="[name, path, use] in colours" :key="name" :class="styles.swatch"><span :class="styles.chip" :style="{ background: token.var(`colors.${path}`) }" /><span :class="styles.name">{{ name }}</span><span :class="styles.muted">{{ use }}</span></div>
			</Section>
			<Section title="States">
				<div :class="styles.marks"><span v-for="[status, name] in statuses" :key="status" :class="styles.mark"><StatusMark :status="status" />{{ name }}</span></div>
			</Section>
			<Section title="Rows">
				<Item status="running" title="Retry landings, name calling extensions, reserve refs" meta="83, tartan / test is running" to="/pull" />
				<Item pick picked status="landed" title="Install OpenSpec" meta="A row that is a button" />
			</Section>
			<Section title="Type"><p v-for="[name, use] in sizes" :key="name" :style="size(name)">{{ use }}</p></Section>
			<Section title="The one tartan thing"><Weave :days="activity" :end="today" /></Section>
			<Section title="Icons" :count="Object.keys(icons).length"><div :class="styles.icons"><IconButton v-for="name in (Object.keys(icons) as IconName[])" :key="name" :icon="name" :label="name" /></div></Section>
		</template>
	</Page>
</template>
