<script setup lang="ts">
/**
 * The application shell: the header with breadcrumbs, theme, settings and the account menu,
 * and the routed view. A signed-in person the forge does not admit sees only the private-forge
 * page (design D15), which makes no request beyond `GET /-/api/me`; a reader sees the
 * read-only notice under the header, and a participant what they may do. Beside the page, the
 * sidebar shows the tree of groups and repositories, and the breadcrumbs name the page's node
 * by its path. The inbox button shows the unread count, read when the
 * person is known, on each navigation, and every minute.
 */
import { computed, onBeforeUnmount, watch } from "vue";
import { RouterLink, RouterView, useRoute, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { badge, button, card } from "styled-system/recipes";
import { account, describeMe, isParticipant, isPrivate, isReadOnly, signedIn } from "../lib/account.ts";
import { PARTICIPANT_MESSAGE, READ_ONLY_MESSAGE } from "../lib/api.ts";
import { client, loadAccount, signOut } from "../lib/client.ts";
import { layout } from "../lib/layout.ts";
import { inbox } from "../lib/notifications.ts";
import { settings, type ThemePreference } from "../lib/settings.ts";
import { OPEN_TO_EVERYONE_SIGNED_IN } from "../router.ts";
import AccountMenu from "./AccountMenu.vue";
import Icon, { type IconName } from "./ui/Icon.vue";
import Logo from "./ui/Logo.vue";
import ProblemAlert from "./ui/ProblemAlert.vue";
import Toaster from "./ds/Toaster.vue";
import { ancestry, joinPath, nodeLocation, orgParam } from "../lib/paths.ts";
import TreeNav from "./TreeNav.vue";

const route = useRoute();
const router = useRouter();

const open = computed(() => OPEN_TO_EVERYONE_SIGNED_IN.includes(String(route.name)));
const showPrivate = computed(() => isPrivate.value && !open.value);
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
const wide = computed(() => layout.wide);
/** The sidebar: everywhere a person who reads the forge browses it. */
const showTree = computed(() => !showPrivate.value && !open.value && !showError.value && Boolean(signedIn.value));

const themes: { value: ThemePreference; icon: IconName; label: string }[] = [
	{ value: "system", icon: "monitor", label: "System theme" },
	{ value: "light", icon: "sun", label: "Light theme" },
	{ value: "dark", icon: "moon", label: "Dark theme" },
];
/** How often the unread count is read again while the page stays open. */
const UNREAD_EVERY_MS = 60_000;
const showInbox = computed(() => Boolean(signedIn.value) && !showPrivate.value);
const refreshUnread = async () => {
	if (!showInbox.value) return;
	try {
		inbox.unread = (await client.notifications({ unread: true, n: 1 })).unread;
	} catch {
		// The count is a hint; the inbox page shows any failure.
	}
};
watch([showInbox, () => route.fullPath, () => settings.sandbox], () => void refreshUnread(), { immediate: true });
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
	header: css({
		position: "sticky",
		top: 0,
		zIndex: 20,
		bg: "bg.surface/85",
		backdropFilter: "saturate(1.4) blur(10px)",
		// The sett stripe: the forge's signature under its header.
		_after: { content: "''", display: "block", h: "2px", backgroundImage: "token(gradients.sett)" },
	}),
	bar: css({
		display: "flex",
		alignItems: "center",
		gap: "3",
		h: "12",
		px: { base: "4", md: "6" },
		mx: "auto",
	}),
	brand: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "2",
		fontWeight: "semibold",
		fontSize: "lg",
		letterSpacing: "-0.01em",
		borderRadius: "md",
		focusRing: "outside",
	}),
	crumbs: css({
		display: "flex",
		alignItems: "center",
		gap: "1",
		minW: 0,
		color: "fg.muted",
		"& a": {
			px: "1.5",
			py: "1",
			borderRadius: "md",
			whiteSpace: "nowrap",
			overflow: "hidden",
			textOverflow: "ellipsis",
			_hover: { bg: "bg.subtle", color: "fg.default" },
			focusRing: "outside",
		},
	}),
	current: css({ color: "fg.default", fontWeight: "medium" }),
	sep: css({ color: "fg.subtle" }),
	spacer: css({ flex: 1 }),
	main: css({ mx: "auto", px: { base: "4", md: "6" }, py: { base: "6", md: "8" }, minW: 0, w: "full" }),
	shell: css({ display: { base: "block", lg: "grid" }, gridTemplateColumns: "15rem minmax(0, 1fr)" }),
	sidebar: css({
		display: { base: "none", lg: "block" },
		position: "sticky",
		top: "12",
		alignSelf: "start",
		maxH: "calc(100vh - token(sizes.12))",
		overflowY: "auto",
		px: "3",
		py: "6",
		borderRightWidth: "1px",
		borderColor: "border.default",
	}),
	narrow: css({ maxW: "6xl" }),
	wideMain: css({ maxW: "none" }),
	inbox: css({ position: "relative" }),
	unread: css({
		position: "absolute",
		top: "0",
		right: "0",
		minW: "4",
		h: "4",
		px: "1",
		borderRadius: "full",
		bg: "accent.solid",
		color: "accent.contrast",
		fontSize: "xs",
		fontWeight: "semibold",
		textAlign: "center",
	}),
	hideSm: css({ display: { base: "none", sm: "inline" } }),
	notice: css({
		display: "flex",
		alignItems: "center",
		gap: "2",
		px: { base: "4", md: "6" },
		py: "2",
		fontSize: "md",
		bg: "warning.subtle",
		color: "warning.fg",
		borderBottomWidth: "1px",
		borderColor: "warning.border",
	}),
	private: css({ maxW: "xl", mx: "auto", mt: "12" }),
	privateBody: css({ display: "grid", gap: "4", textAlign: "center", justifyItems: "center" }),
	privateTitle: css({ fontSize: "xl", fontWeight: "semibold" }),
};
const cardStyles = card();
</script>

<template>
	<a href="#main" :class="styles.skip">Skip to content</a>
	<header :class="styles.header">
		<div :class="styles.bar">
			<RouterLink to="/" :class="styles.brand" aria-label="Tartan home">
				<Logo :size="24" />
				<span :class="styles.hideSm">Tartan</span>
			</RouterLink>
			<nav v-if="crumbs.length" :class="styles.crumbs" aria-label="Breadcrumb" data-testid="breadcrumbs">
				<template v-for="(crumb, i) in crumbs" :key="crumb.path">
					<Icon name="chevron-right" :size="14" :class="styles.sep" />
					<RouterLink
						:to="nodeLocation(crumb.path)"
						:class="i === crumbs.length - 1 && styles.current"
						:aria-current="i === crumbs.length - 1 && route.name === 'node' ? 'page' : undefined"
					>{{ crumb.slug }}</RouterLink>
				</template>
			</nav>
			<span :class="styles.spacer" />
			<RouterLink
				v-if="settings.sandbox"
				:to="{ name: 'settings' }"
				:class="badge({ tone: 'warning' })"
				title="Requests are answered by sample data in this browser. Turn it off in Settings."
			>
				<Icon name="sandbox" :size="12" /> Sandbox
			</RouterLink>
			<button
				type="button"
				:class="button({ variant: 'ghost', size: 'sm' })"
				:aria-label="`${theme.label}. Switch theme`"
				:title="theme.label"
				@click="nextTheme"
			>
				<Icon :name="theme.icon" />
			</button>
			<RouterLink
				v-if="showInbox"
				:to="{ name: 'inbox' }"
				:class="[button({ variant: 'ghost', size: 'sm' }), styles.inbox]"
				:aria-label="inbox.unread ? `Inbox, ${inbox.unread} unread` : 'Inbox'"
				title="Inbox"
				data-testid="inbox-link"
			>
				<Icon name="inbox" />
				<span v-if="inbox.unread" :class="styles.unread" data-testid="unread-count">{{ unreadLabel }}</span>
			</RouterLink>
			<RouterLink
				v-if="!showPrivate"
				:to="{ name: 'settings' }"
				:class="button({ variant: 'ghost', size: 'sm' })"
				aria-label="Settings"
				title="Settings"
			>
				<Icon name="settings" />
			</RouterLink>
			<AccountMenu v-if="!showPrivate" />
		</div>
		<div v-if="isParticipant && !showPrivate" :class="styles.notice" role="note" data-participant-notice>
			<Icon name="issue-open" :size="14" /> {{ PARTICIPANT_MESSAGE }}
		</div>
		<div v-else-if="isReadOnly && !showPrivate" :class="styles.notice" role="note" data-read-only-notice>
			<Icon name="lock" :size="14" /> {{ READ_ONLY_MESSAGE }}
		</div>
	</header>
	<div :class="showTree ? styles.shell : undefined">
	<aside v-if="showTree" :class="styles.sidebar">
		<TreeNav />
	</aside>
	<main id="main" tabindex="-1" :class="[styles.main, wide ? styles.wideMain : styles.narrow]">
		<section v-if="showPrivate" :class="[cardStyles.root, styles.private]" data-private-forge>
			<div :class="[cardStyles.body, styles.privateBody]">
				<Icon name="lock" :size="28" />
				<p :class="styles.privateTitle">This forge is private; ask an owner for access.</p>
				<p>
					You are signed in as
					<strong>{{ signedIn ? describeMe(signedIn) : "" }}</strong>.
				</p>
				<button type="button" :class="button()" @click="leave">
					<Icon name="logout" :size="14" /> Sign out
				</button>
			</div>
		</section>
		<ProblemAlert v-else-if="showError" :error="account.error" title="Could not tell who you are" @retry="loadAccount(true)" />
		<RouterView v-else />
	</main>
	</div>
	<Toaster />
</template>
