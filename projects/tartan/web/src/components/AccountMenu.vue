<script setup lang="ts">
/**
 * The header's account menu: who is signed in, whether they own the forge, and signing out.
 * It shows only what `GET /-/api/me` answered, so it makes no request of its own.
 */
import { RouterLink, useRouter } from "vue-router";
import { css } from "styled-system/css";
import { badge, button } from "styled-system/recipes";
import { describeMe, signedIn } from "../lib/account.ts";
import { signOut } from "../lib/client.ts";
import { notify } from "../lib/toast.ts";
import Icon from "./ui/Icon.vue";
import Avatar from "./ds/Avatar.vue";
import Id from "./ui/Id.vue";

const router = useRouter();

const leave = async () => {
	try {
		await signOut();
		await router.push({ name: "sign-in" });
	} catch (error) {
		notify(error instanceof Error ? error.message : String(error), "danger");
	}
};

const styles = {
	root: css({ position: "relative", "& > summary": { listStyle: "none" }, "& > summary::-webkit-details-marker": { display: "none" } }),
	wideOnly: css({ display: { base: "none", md: "inline-flex" } }),
	summary: css({ display: "inline-flex", alignItems: "center", gap: "1.5", cursor: "pointer" }),
	panel: css({
		position: "absolute",
		right: 0,
		mt: "2",
		minW: "64",
		maxW: "calc(100vw - token(spacing.8))",
		bg: "bg.surface",
		borderWidth: "1px",
		borderColor: "border.default",
		borderRadius: "lg",
		boxShadow: "lg",
		p: "3",
		display: "grid",
		gap: "2",
		zIndex: 30,
	}),
	did: css({ fontSize: "sm", minW: 0 }),
	row: css({ display: "flex", alignItems: "center", gap: "2" }),
};
</script>

<template>
	<details v-if="signedIn" :class="styles.root" data-account-menu>
		<summary :class="[button({ variant: 'ghost', size: 'sm' }), styles.summary]" aria-label="Account">
			<Avatar :name="describeMe(signedIn).replace(/^@/, '')" size="sm" />
			<span :class="styles.wideOnly">{{ describeMe(signedIn) }}</span>
			<span v-if="signedIn.owner" :class="[badge({ tone: 'accent' }), styles.wideOnly]" data-owner-badge>owner</span>
		</summary>
		<div :class="styles.panel">
			<div :class="styles.row"><strong>{{ describeMe(signedIn) }}</strong></div>
			<div :class="styles.did"><Id :value="signedIn.did ?? signedIn.account" muted /></div>
			<RouterLink :to="{ name: 'settings' }" :class="button({ size: 'sm', variant: 'ghost' })">
				<Icon name="settings" :size="14" /> Settings, tokens and sessions
			</RouterLink>
			<button type="button" :class="button({ size: 'sm' })" @click="leave">
				<Icon name="logout" :size="14" /> Sign out
			</button>
		</div>
	</details>
</template>
