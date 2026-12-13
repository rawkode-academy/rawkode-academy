<script setup lang="ts">
/**
 * The application shell: the header with breadcrumbs, theme, settings and the account menu,
 * and the routed view. Visitors can browse the public tree. A reader sees the
 * read-only notice under the header, and a participant what they may do. Beside the page, the
 * sidebar shows the tree of groups and repositories, and the breadcrumbs name the page's node
 * by its path. The inbox button shows the unread count, read when the
 * person is known, on each navigation, and every minute. Every page takes the window's full
 * width, so the page never moves between tabs; the sidebar collapses beside a wide page and
 * opens as a drawer over a narrow one.
 */
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { RouterLink, RouterView, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { badge, button, card } from "styled-system/recipes";
import { account, describeMe, isParticipant, isPrivate, isReadOnly, signedIn } from "../lib/account.ts";
import { PARTICIPANT_MESSAGE, READ_ONLY_MESSAGE } from "../lib/api.ts";
import { client, loadAccount, signOut } from "../lib/client.ts";
import { shell, toggleSidebar, useWide } from "../lib/layout.ts";
import { inbox } from "../lib/notifications.ts";
import { settings, type ThemePreference } from "../lib/settings.ts";
import { OPEN_TO_EVERYONE_SIGNED_IN } from "../router.ts";
import AccountMenu from "./AccountMenu.vue";
import Icon, { type IconName } from "./ui/Icon.vue";
import Logo from "./ui/Logo.vue";
import ProblemAlert from "./ui/ProblemAlert.vue";
import Toaster from "./ds/Toaster.vue";
import Button from "./ds/Button.vue";
import IconButton from "./ds/IconButton.vue";
import { ancestry, joinPath, nodeLocation, orgParam } from "../lib/paths.ts";
import TreeNav from "./TreeNav.vue";
import CommandPalette from "./CommandPalette.vue";
import Kbd from "./ds/Kbd.vue";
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

/** The node the page shows, as breadcrumbs: each group above it, then the node itself. */
const crumbs = computed(() => {
	if (route.name === "node") return ancestry(([] as string[]).concat(route.params.path ?? []).join("/"));
	if (typeof route.params.repo === "string") return ancestry(joinPath(orgParam(route.params), route.params.repo));
	return [];
});
/** The sidebar: everywhere a person who reads the forge browses it. */
const showTree = computed(() => !showPrivate.value && !open.value && !showError.value && Boolean(account.me));
const wide = useWide();
const sidebar = ref<HTMLElement | null>(null);
// The drawer closes on navigating and on Escape, and takes focus when it opens.
watch(() => route.fullPath, () => (shell.drawer = false));
watch(
	() => shell.drawer,
	(drawer) => drawer && void nextTick(() => sidebar.value?.querySelector<HTMLElement>("input, a, button")?.focus()),
);
const onKey = (event: KeyboardEvent) => {
	if (event.key === "Escape" && shell.drawer) shell.drawer = false;
};
onMounted(() => addEventListener("keydown", onKey));
onBeforeUnmount(() => removeEventListener("keydown", onKey));
const sidebarLabel = computed(() => (shell.drawer || !shell.collapsed ? "Hide the sidebar" : "Show the sidebar"));

const themes: { value: ThemePreference; icon: IconName; label: string }[] = [
	{ value: "system", icon: "monitor", label: "System theme" },
	{ value: "light", icon: "sun", label: "Light theme" },
	{ value: "dark", icon: "moon", label: "Dark theme" },
];
/** How often the unread count is read again while the page stays open. */
const UNREAD_EVERY_MS = 60_000;
const showInbox = computed(() => Boolean(signedIn.value) && !isPrivate.value);
const refreshUnread = async () => {
	if (!showInbox.value) return;
	try {
		inbox.unread = (await client.notifications({ unread: true, n: 1 })).unread;
	} catch {
		// The count is a hint; the inbox page shows any failure.
	}
};
// The initial route isn't known until the guard completes. The inbox's own
// first page already supplies the count, and changing a line/hash is not a visit.
watch([showInbox, () => route.name, () => route.path, () => settings.sandbox], () => {
	if (route.matched.length && route.name !== "inbox") void refreshUnread();
}, { immediate: true });
const poll = setInterval(() => void refreshUnread(), UNREAD_EVERY_MS);
onBeforeUnmount(() => clearInterval(poll));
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
	// The sett stripe: the forge's signature along the top of the window.
	stripe: css({ position: "fixed", insetInline: 0, top: 0, h: "2px", zIndex: "header", backgroundImage: "token(gradients.sett)" }),
	shell: css({ display: "grid", gridTemplateColumns: "minmax(0, 1fr)", minH: "100dvh" }),
	withTree: css({ lg: { gridTemplateColumns: "16.5rem minmax(0, 1fr)" } }),
	column: css({ display: "flex", flexDirection: "column", minW: 0 }),
	header: css({
		position: "sticky",
		top: 0,
		zIndex: "header",
		bg: "bg.canvas/85",
		backdropFilter: "saturate(1.4) blur(12px)",
		borderBottomWidth: "1px",
		borderColor: "border.subtle",
		pt: "2px",
	}),
	bar: css({ display: "flex", alignItems: "center", gap: "1.5", h: "12", px: { base: "3", md: "6" } }),
	brand: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "2.5",
		fontWeight: "semibold",
		fontSize: "lg",
		letterSpacing: "-0.015em",
		borderRadius: "md",
		px: "1.5",
		py: "1",
		focusRing: "outside",
		_hover: { bg: "bg.hover" },
	}),
	mobileBrand: css({ lg: { display: "none" } }),
	crumbs: css({
		display: "flex",
		alignItems: "center",
		gap: "0.5",
		minW: 0,
		flexShrink: 1,
		overflow: "hidden",
		color: "fg.muted",
		fontSize: "md",
		"& > [data-crumb]:not(:last-child)": { display: { base: "none", md: "inline-flex" } },
		"& a": {
			px: "2",
			py: "1",
			borderRadius: "md",
			minW: 0,
			whiteSpace: "nowrap",
			overflow: "hidden",
			textOverflow: "ellipsis",
			_hover: { bg: "bg.hover", color: "fg.default" },
			focusRing: "outside",
		},
	}),
	crumb: css({ display: "inline-flex", alignItems: "center", gap: "0.5", minW: 0 }),
	current: css({ color: "fg.default", fontWeight: "medium" }),
	sep: css({ color: "fg.subtle", opacity: 0.6, "[data-crumb]:first-child > &": { display: { lg: "none" } } }),
	spacer: css({ flex: 1 }),
	// The command palette's trigger: a search field's look, centred in the spare room.
	find: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		h: "8",
		px: "2.5",
		w: { base: "auto", md: "72" },
		flexShrink: 0,
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "md",
		bg: "bg.subtle",
		color: "fg.subtle",
		fontSize: "md",
		cursor: "pointer",
		_hover: { borderColor: "border.strong", color: "fg.muted" },
		focusRing: "outside",
	}),
	findLabel: css({ display: { base: "none", md: "inline" }, flex: 1, minW: 0, textAlign: "left", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }),
	findKeys: css({ display: { base: "none", md: "inline-flex" } }),
	main: css({ px: { base: "4", md: "8" }, py: { base: "5", md: "8" }, minW: 0, w: "full", flex: 1 }),
	sidebar: css({
		position: "fixed",
		insetBlock: 0,
		left: 0,
		zIndex: "modal",
		w: "min(18rem, 85vw)",
		bg: "bg.sidebar",
		boxShadow: "dialog",
		transform: "translateX(-100%)",
		visibility: "hidden",
		transitionProperty: "transform, visibility",
		transitionDuration: "normal",
		transitionTimingFunction: "default",
		display: "flex",
		flexDirection: "column",
		overscrollBehavior: "contain",
		"&[data-open=true]": { transform: "none", visibility: "visible" },
		lg: {
			position: "sticky",
			top: 0,
			zIndex: "auto",
			alignSelf: "start",
			w: "auto",
			h: "100dvh",
			boxShadow: "none",
			transform: "none",
			visibility: "visible",
			transition: "none",
			borderRightWidth: "1px",
			borderColor: "border.default",
			"&[data-collapsed=true]": { display: "none" },
		},
	}),
	sideTop: css({ display: "flex", alignItems: "center", justifyContent: "space-between", gap: "2", px: "3", pt: "3.5", pb: "2" }),
	sideNav: css({ display: "grid", gap: "0.5", px: "3", pb: "3", borderBottomWidth: "1px", borderColor: "border.subtle" }),
	sideLink: css({
		display: "flex",
		alignItems: "center",
		gap: "2.5",
		h: "8",
		px: "2",
		borderRadius: "md",
		color: "fg.muted",
		fontWeight: "medium",
		focusRing: "inside",
		_hover: { bg: "bg.hover", color: "fg.default" },
		"&[aria-current=page]": { bg: "bg.active", color: "fg.default" },
	}),
	sideCount: css({ ml: "auto", minW: "5", h: "5", px: "1.5", borderRadius: "full", bg: "accent.solid", color: "accent.contrast", fontSize: "xs", fontWeight: "semibold", display: "inline-grid", placeItems: "center" }),
	tree: css({ flex: 1, minH: 0, overflowY: "auto", px: "3", py: "3" }),
	sideFoot: css({ display: "flex", alignItems: "center", gap: "1", px: "3", py: "2.5", borderTopWidth: "1px", borderColor: "border.subtle" }),
	scrim: css({ position: "fixed", inset: 0, zIndex: "overlay", bg: "bg.scrim", lg: { display: "none" } }),
	closeDrawer: css({ lg: { display: "none" } }),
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
	hideSm: css({ display: { base: "none", sm: "inline" } }),
	hideMobile: css({ display: { base: "none", md: "inline-flex" } }),
	hideWide: css({ lg: { display: "none !important" } }),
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
	<a href="#main" :class="styles.skip">Skip to content</a>
	<div :class="styles.stripe" aria-hidden="true" />
	<div :class="[styles.shell, showTree && !shell.collapsed && styles.withTree]">
		<div v-if="showTree && shell.drawer" :class="styles.scrim" aria-hidden="true" data-testid="sidebar-scrim" @click="shell.drawer = false" />
		<aside
			v-if="showTree"
			id="sidebar"
			ref="sidebar"
			:class="styles.sidebar"
			:data-open="shell.drawer"
			:data-collapsed="shell.collapsed"
			aria-label="Groups and repositories"
		>
			<div :class="styles.sideTop">
				<RouterLink to="/" :class="styles.brand" aria-label="Tartan home">
					<Logo :size="22" />
					<span>Tartan</span>
				</RouterLink>
				<span :class="styles.closeDrawer">
					<IconButton icon="x" label="Close the sidebar" no-tooltip @click="shell.drawer = false" />
				</span>
			</div>
			<nav :class="styles.sideNav" aria-label="Forge">
				<RouterLink to="/" :class="styles.sideLink" :aria-current="route.name === 'orgs' ? 'page' : undefined">
					<Icon name="org" :size="16" /> Groups
				</RouterLink>
				<RouterLink v-if="showInbox" :to="{ name: 'inbox' }" :class="styles.sideLink" :aria-current="route.name === 'inbox' ? 'page' : undefined">
					<Icon name="inbox" :size="16" /> Inbox
					<span v-if="inbox.unread" :class="styles.sideCount">{{ unreadLabel }}</span>
				</RouterLink>
				<RouterLink :to="{ name: 'settings' }" :class="styles.sideLink" :aria-current="route.name === 'settings' ? 'page' : undefined">
					<Icon name="settings" :size="16" /> Settings
				</RouterLink>
			</nav>
			<div :class="styles.tree"><TreeNav v-if="shell.drawer || (wide && !shell.collapsed)" /></div>
			<div v-if="settings.sandbox" :class="styles.sideFoot">
				<RouterLink
					:to="{ name: 'settings' }"
					:class="badge({ tone: 'warning' })"
					title="Requests are answered by sample data in this browser. Turn it off in Settings."
				>
					<Icon name="sandbox" :size="12" /> Sandbox data
				</RouterLink>
			</div>
		</aside>
		<div :class="styles.column">
			<header :class="styles.header">
				<div :class="styles.bar">
					<IconButton
						v-if="showTree"
						icon="sidebar"
						:label="sidebarLabel"
						:aria-expanded="shell.drawer || !shell.collapsed"
						aria-controls="sidebar"
						data-testid="sidebar-toggle"
						@click="toggleSidebar"
					/>
					<RouterLink to="/" :class="[styles.brand, showTree && !shell.collapsed && styles.mobileBrand]" aria-label="Tartan home">
						<Logo :size="22" />
						<span :class="styles.hideSm">Tartan</span>
					</RouterLink>
					<nav v-if="crumbs.length" :class="styles.crumbs" aria-label="Breadcrumb" data-testid="breadcrumbs">
						<span v-for="(crumb, i) in crumbs" :key="crumb.path" data-crumb :class="styles.crumb">
							<Icon name="chevron-right" :size="14" :class="styles.sep" />
							<RouterLink
								:to="nodeLocation(crumb.path)"
								:class="i === crumbs.length - 1 && styles.current"
								:aria-current="i === crumbs.length - 1 && route.name === 'node' ? 'page' : undefined"
							>{{ crumb.slug }}</RouterLink>
						</span>
					</nav>
					<span :class="styles.spacer" />
					<button
						v-if="showTree"
						type="button"
						:class="styles.find"
						aria-label="Search or jump to"
						aria-haspopup="dialog"
						aria-keyshortcuts="Control+K Meta+K"
						data-testid="palette-trigger"
						@click="openPalette('search')"
					>
						<Icon name="search" :size="15" />
						<span :class="styles.findLabel">Search or jump to…</span>
						<span :class="styles.findKeys" aria-hidden="true"><Kbd :keys="['Mod', 'K']" /></span>
					</button>
					<RouterLink
						v-if="settings.sandbox"
						:to="{ name: 'settings' }"
						:class="[badge({ tone: 'warning' }), styles.hideMobile, showTree && styles.hideWide]"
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
						:class="[button({ variant: 'ghost', size: 'sm', iconOnly: true }), showTree && styles.hideWide]"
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
				<div v-if="isParticipant && !showPrivate" :class="styles.notice" role="note" data-participant-notice>
					<Icon name="issue-open" :size="14" /> {{ PARTICIPANT_MESSAGE }}
				</div>
				<div v-else-if="isReadOnly && !showPrivate && !open" :class="styles.notice" role="note" data-read-only-notice>
					<Icon name="lock" :size="14" /> {{ READ_ONLY_MESSAGE }}
				</div>
			</header>
			<main id="main" tabindex="-1" :class="styles.main">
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
			</main>
		</div>
	</div>
	<CommandPalette v-if="showTree" />
	<Toaster />
</template>
