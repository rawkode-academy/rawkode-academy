<script setup lang="ts">
/** Place and account tools belong to the shell. Each route owns the content on both sides. */
import { computed, onBeforeUnmount, provide, ref, shallowRef, watch } from "vue";
import { RouterLink, RouterView, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { badge, button, card } from "styled-system/recipes";
import { account, describeMe, isParticipant, isPrivate, isReadOnly, signedIn } from "../lib/account.ts";
import { PARTICIPANT_MESSAGE, READ_ONLY_MESSAGE } from "../lib/api.ts";
import { client, loadAccount, signOut } from "../lib/client.ts";
import { workOutlet, pageSide } from "../lib/layout.ts";
import { explain, inbox, reviewTarget, type Notification } from "../lib/notifications.ts";
import { settings, type ThemePreference } from "../lib/settings.ts";
import { OPEN_TO_EVERYONE_SIGNED_IN } from "../router.ts";
import AccountMenu from "./AccountMenu.vue";
import { Icon, type IconName, Toaster, Button, Dialog, IconButton, Item, Page, PlaceBar, Section, type PlaceStep } from "./ds/index.ts";
import ProblemAlert from "./ui/ProblemAlert.vue";
import { ancestry, joinPath, nodeLocation, orgParam, projectLocation } from "../lib/paths.ts";
import TreeNav from "./TreeNav.vue";
import CommandPalette from "./CommandPalette.vue";
import { openPalette } from "../lib/command-palette.ts";

const route = useRoute();
const router = useRouter();

const open = computed(() => OPEN_TO_EVERYONE_SIGNED_IN.includes(String(route.name)));
const showPrivate = computed(() => isPrivate.value && route.meta.requiresAuth && !open.value);
const showError = computed(() => account.status === "error" && route.name !== "sign-in");

const leave = async () => {
	await signOut();
	await router.push({ name: "sign-in" });
};

const canBrowse = computed(() => !showPrivate.value && !open.value && !showError.value && Boolean(account.me));
const browsing = ref(false);
const side = ref<"main" | "work">("main");
const work = shallowRef<HTMLElement | null>(null);
provide(workOutlet, work);
provide(pageSide, side);

const pageNames: Record<string, string> = {
	orgs: "Repositories", settings: "Settings", "repo-settings": "Settings", inbox: "Inbox",
	"code-tree": "Files", "code-blob": "File", "code-search": "Search", changes: "Changes",
	change: "Change", activity: "Activity", import: "Import", "commit-signature": "Signature",
	design: "Design system", "cli-login": "CLI sign-in", "allow-main": "Allow push", "sign-in": "Sign in",
};
const steps = computed<PlaceStep[]>(() => {
	if (showPrivate.value || showError.value) return [];
	const path = route.name === "node" ? ([] as string[]).concat(route.params.path ?? []).join("/")
		: typeof route.params.repo === "string" ? joinPath(orgParam(route.params), route.params.repo) : "";
	const list: PlaceStep[] = path ? ancestry(path).map((step) => ({ label: step.slug, to: nodeLocation(step.path) })) : [];
	if (typeof route.params.project === "string" && typeof route.params.repo === "string") {
		list.push({ label: route.params.project, to: projectLocation(orgParam(route.params), route.params.repo, route.params.project) });
	}
	const page = pageNames[String(route.name)] ?? route.params.alias ?? route.params.ext;
	if (page && route.name !== "orgs") list.push({ label: String(page) });
	return list;
});
const pageTitle = computed(() => steps.value.at(-1)?.label ?? "Tartan");
const mainLabel = computed(() => pageNames[String(route.name)] ?? (route.name === "node" ? "Overview" : "Page"));
watch(() => route.path, () => {
	side.value = "main";
	browsing.value = false;
});

const themes: { value: ThemePreference; icon: IconName; label: string }[] = [
	{ value: "system", icon: "monitor", label: "System theme" },
	{ value: "light", icon: "sun", label: "Light theme" },
	{ value: "dark", icon: "moon", label: "Dark theme" },
];
/** How often the unread count is read again while the page stays open. */
const UNREAD_EVERY_MS = 60_000;
const showInbox = computed(() => Boolean(signedIn.value) && !isPrivate.value);
const preview = ref<Notification[]>([]);
let generation = 0;
const refreshUnread = async () => {
	const current = ++generation;
	if (!showInbox.value) return;
	try {
		const page = await client.notifications({ unread: true, n: 4 });
		if (current !== generation) return;
		inbox.unread = page.unread;
		preview.value = page.notifications;
	} catch {
		// The count is a hint; the inbox page shows any failure.
	}
};
// The initial route isn't known until the guard completes. The inbox's own
// first page already supplies the count, and changing a line/hash is not a visit.
watch([showInbox, signedIn, () => route.name, () => route.path, () => settings.sandbox], () => {
	generation++;
	preview.value = [];
	if (route.matched.length && route.name !== "inbox") void refreshUnread();
}, { immediate: true });
const poll = setInterval(() => void refreshUnread(), UNREAD_EVERY_MS);
onBeforeUnmount(() => {
	generation++;
	clearInterval(poll);
});
const unreadLabel = computed(() => (inbox.unread > 99 ? "99+" : String(inbox.unread)));

const theme = computed(() => themes.find((t) => t.value === settings.theme) ?? themes[0]!);
const nextTheme = () => {
	const index = themes.findIndex((t) => t.value === settings.theme);
	settings.theme = themes[(index + 1) % themes.length]!.value;
};

const styles = {
	skip: css({
		position: "absolute",
		left: "2",
		top: "-16",
		zIndex: 100,
		bg: "bg.surface",
		px: "3",
		py: "2",
		borderRadius: "md",
		_focus: { top: "2", boxShadow: "md" },
	}),
	place: css({ display: "flex", gap: "2", alignItems: "center", minW: 0, "& nav": { minW: 0, flex: 1 } }),
	tools: css({ display: "flex", minH: "15", py: "2", alignItems: "center", flexWrap: "wrap", gap: "1.5", minW: 0 }),
	find: css({
		display: "inline-flex", alignItems: "center", gap: "2", flex: "1 1 auto",
		h: "8", px: "2", borderWidth: "1px", borderColor: "border.default", borderRadius: "md",
		color: "fg.muted", cursor: "pointer", _hover: { color: "fg.default", borderColor: "border.strong" }, focusRing: "outside",
	}),
	lab: css({ fontSize: "sm" }),
	main: css({ minW: 0, maxW: "100%", outline: "none" }),
	inbox: css({ position: "relative" }),
	unread: css({
		position: "absolute",
		top: "0.5",
		right: "0.5",
		minW: "4",
		h: "4",
		px: "1",
		borderRadius: "full",
		bg: "accent.solid",
		color: "accent.contrast",
		fontSize: "xs",
		lineHeight: "16px",
		fontWeight: "semibold",
		textAlign: "center",
		boxShadow: "0 0 0 2px var(--colors-bg-canvas)",
	}),
	notice: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: { base: "4", md: "8" },
		py: "2",
		fontSize: "md",
		bg: "warning.subtle",
		color: "warning.fg",
		borderTopWidth: "1px",
		borderColor: "warning.border",
	}),
	private: css({ maxW: "xl", mx: "auto", mt: "12" }),
	privateBody: css({ display: "grid", gap: "4", textAlign: "center", justifyItems: "center", py: "6" }),
	privateTitle: css({ fontSize: "xl", fontWeight: "semibold" }),
};
const cardStyles = card();
</script>

<template>
	<a href="#main" :class="styles.skip" @click="side = 'main'">Skip to content</a>
	<Page v-model:side="side" :title="pageTitle" :main-label="mainLabel" :stacked="!canBrowse">
		<template #place>
			<div :class="styles.place">
				<PlaceBar :steps="steps" :home="{ label: 'Tartan', to: '/' }" data-testid="breadcrumbs" />
				<IconButton v-if="canBrowse" icon="org" label="Browse groups and repositories" aria-haspopup="dialog" data-testid="browse-tree" @click="browsing = true" />
			</div>
		</template>
		<template #tools>
			<div :class="styles.tools">
				<button
					v-if="canBrowse"
					type="button"
					:class="styles.find"
					aria-label="Search or jump to"
					aria-haspopup="dialog"
					aria-keyshortcuts="Control+K Meta+K"
					data-testid="palette-trigger"
					@click="openPalette('search')"
				>
					<Icon name="search" :size="15" />
					<span :class="styles.lab">Find…</span>
				</button>
				<RouterLink
					v-if="settings.sandbox"
					:to="{ name: 'settings' }"
					:class="badge({ tone: 'warning' })"
					title="Requests are answered by sample data in this browser. Turn it off in Settings."
				>
					<Icon name="sandbox" :size="12" /> Sandbox
				</RouterLink>
				<IconButton :icon="theme.icon" :label="`${theme.label}. Switch theme`" @click="nextTheme" />
				<RouterLink
					v-if="showInbox"
					:to="{ name: 'inbox' }"
					:class="[button({ variant: 'ghost', size: 'sm', iconOnly: true }), styles.inbox]"
					:aria-label="inbox.unread ? `Inbox, ${inbox.unread} unread` : 'Inbox'"
					title="Inbox"
					data-testid="inbox-link"
				>
					<Icon name="inbox" />
					<span v-if="inbox.unread" :class="styles.unread" data-testid="unread-count">{{ unreadLabel }}</span>
				</RouterLink>
				<RouterLink
					v-if="signedIn && !isPrivate"
					:to="{ name: 'settings' }"
					:class="button({ variant: 'ghost', size: 'sm', iconOnly: true })"
					aria-label="Settings"
					title="Settings"
				>
					<Icon name="settings" />
				</RouterLink>
				<AccountMenu v-if="signedIn && !showPrivate" />
				<RouterLink
					v-else-if="account.me?.anonymous && route.name !== 'sign-in'"
					:to="{ name: 'sign-in', query: { return_to: route.fullPath } }"
					:class="button({ size: 'sm' })"
				>Sign in</RouterLink>
			</div>
		</template>
		<div id="main" tabindex="-1" :class="styles.main">
			<div v-if="isParticipant && !showPrivate" :class="styles.notice" role="note" data-participant-notice>
				<Icon name="issue-open" :size="14" /> {{ PARTICIPANT_MESSAGE }}
			</div>
			<div v-else-if="isReadOnly && !showPrivate && !open" :class="styles.notice" role="note" data-read-only-notice>
				<Icon name="lock" :size="14" /> {{ READ_ONLY_MESSAGE }}
			</div>
			<section v-if="showPrivate" :class="[cardStyles.root, styles.private]" data-private-forge>
				<div :class="[cardStyles.body, styles.privateBody]">
					<Icon name="lock" :size="28" />
					<p :class="styles.privateTitle">Ask an owner for access to this page.</p>
					<p>
						You are signed in as
						<strong>{{ signedIn ? describeMe(signedIn) : "" }}</strong>.
					</p>
					<Button icon="logout" @click="leave">Sign out</Button>
				</div>
			</section>
			<ProblemAlert v-else-if="showError" :error="account.error" title="Could not tell who you are" @retry="loadAccount(true)" />
			<RouterView v-else />
		</div>
		<template #work>
			<div ref="work" data-testid="page-work" />
			<Section v-if="showInbox && preview.length && route.name !== 'inbox'" title="Waiting for you" :count="inbox.unread">
				<Item
					v-for="item in preview" :key="item.n" :title="explain(item).text"
					:meta="item.repo_path ?? undefined" :to="reviewTarget(item) ?? { name: 'inbox' }"
				/>
			</Section>
			<Section v-if="canBrowse" title="Forge">
				<Item title="Groups and repositories" to="/" :current="route.name === 'orgs'" />
				<Item v-if="showInbox" title="Inbox" :meta="inbox.unread ? unreadLabel + ' unread' : undefined" :to="{ name: 'inbox' }" :current="route.name === 'inbox'" />
				<Item title="Settings" :to="{ name: 'settings' }" :current="route.name === 'settings'" />
			</Section>
		</template>
	</Page>
	<Dialog v-if="canBrowse" v-model:open="browsing" title="Groups and repositories">
		<TreeNav />
	</Dialog>
	<CommandPalette v-if="canBrowse" @browse="browsing = true" />
	<Toaster />
</template>
