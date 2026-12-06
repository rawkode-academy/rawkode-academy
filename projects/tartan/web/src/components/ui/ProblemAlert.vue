<script setup lang="ts">
/**
 * Shows why a request failed: the gateway's own message and error kind, the request it
 * answered, and the problem body (never a raw response) for anyone debugging the forge. A
 * gateway that did not answer at all gets plain words instead, and in development an offer
 * to explore the sandbox.
 */
import { computed } from "vue";
import { RouterLink } from "vue-router";
import { css } from "styled-system/css";
import { badge, button } from "styled-system/recipes";
import { ApiError, isUnreachable } from "../../lib/api.ts";
import { gatewayOrigin, settings } from "../../lib/settings.ts";
import Icon from "./Icon.vue";

const props = defineProps<{ error: unknown; title?: string; compact?: boolean; noRetry?: boolean }>();
const emit = defineEmits<{ retry: [] }>();

const apiError = computed(() => (props.error instanceof ApiError ? props.error : null));

const unreachable = computed(() => isUnreachable(props.error));
/** Where the page reaches the gateway, for the unreachable message. */
const address = computed(() => gatewayOrigin());
const canExplore = computed(() => import.meta.env.DEV && !settings.sandbox);

const heading = computed(() => {
	if (unreachable.value) return "Can't reach the forge.";
	if (props.title) return props.title;
	const e = apiError.value;
	if (!e) return "Something went wrong";
	if (e.status === 401) return "You are signed out";
	if (e.status === 403) return "Not allowed";
	if (e.status === 404) return "Not found";
	if (e.status === 409) return "Conflict";
	if (e.kind === "invalid" || e.status === 400) return "The request was refused";
	if (e.status >= 500) return "The forge could not answer";
	return `Request failed (HTTP ${e.status})`;
});

const message = computed(() => {
	if (apiError.value) return apiError.value.message;
	if (props.error instanceof Error) return props.error.message;
	return String(props.error);
});

const raw = computed(() =>
	apiError.value?.problem ? JSON.stringify(apiError.value.problem, null, 2) : null
);

const styles = {
	root: css({
		display: "flex",
		gap: "3",
		borderWidth: "1px",
		borderColor: "danger.border",
		bg: "danger.subtle",
		color: "fg.default",
		borderRadius: "lg",
		p: "4",
		"&[data-compact=true]": { p: "3" },
		"&[data-unreachable=true]": { borderColor: "warning.border", bg: "warning.subtle" },
	}),
	icon: css({ color: "danger.fg", mt: "0.5", "[data-unreachable=true] > &": { color: "warning.fg" } }),
	body: css({ display: "flex", flexDirection: "column", gap: "1.5", minW: 0, flex: 1 }),
	heading: css({ fontWeight: "semibold", color: "danger.fg", "[data-unreachable=true] &": { color: "warning.fg" } }),
	message: css({ wordBreak: "break-word" }),
	meta: css({ display: "flex", flexWrap: "wrap", alignItems: "center", gap: "2", color: "fg.muted", fontSize: "xs" }),
	code: css({ fontFamily: "mono", fontSize: "xs" }),
	details: css({ fontSize: "xs", color: "fg.muted", "& summary": { cursor: "pointer", w: "fit-content" } }),
	pre: css({
		mt: "2",
		p: "2",
		bg: "bg.surface",
		borderRadius: "md",
		borderWidth: "1px",
		borderColor: "border.default",
		overflowX: "auto",
		fontFamily: "mono",
	}),
	actions: css({ display: "flex", gap: "2", mt: "1", flexWrap: "wrap" }),
};
</script>

<template>
	<div :class="styles.root" :data-compact="props.compact" :data-unreachable="unreachable" role="alert">
		<Icon name="alert" :size="18" :class="styles.icon" />
		<div :class="styles.body">
			<div :class="styles.heading">{{ heading }}</div>
			<div v-if="unreachable" :class="styles.message" data-unreachable-message>
				The gateway at <code :class="styles.code">{{ address }}</code> didn't answer.
			</div>
			<div v-else :class="styles.message">{{ message }}</div>
			<div v-if="apiError && !unreachable" :class="styles.meta">
				<span v-if="apiError.kind" :class="badge({ tone: 'danger' })">{{ apiError.kind }}</span>
				<span :class="styles.code">{{ apiError.method }} {{ apiError.path }}</span>
				<span v-if="apiError.status">· HTTP {{ apiError.status }}</span>
			</div>
			<details v-if="raw && !props.compact" :class="styles.details">
				<summary>Problem details</summary>
				<pre :class="styles.pre">{{ raw }}</pre>
			</details>
			<div :class="styles.actions">
				<button
					v-if="!props.noRetry"
					type="button"
					:class="button({ size: 'sm' })"
					@click="emit('retry')"
				>
					<Icon name="refresh" :size="14" /> Try again
				</button>
				<button
					v-if="unreachable && canExplore"
					type="button"
					:class="button({ size: 'sm', variant: 'ghost' })"
					data-explore-sandbox
					@click="settings.sandbox = true"
				>
					<Icon name="sandbox" :size="14" /> Explore the sandbox
				</button>
				<RouterLink
					v-if="apiError && apiError.status === 401 && !settings.sandbox"
					:to="{ name: 'sign-in' }"
					:class="button({ size: 'sm', variant: 'ghost' })"
				>
					<Icon name="user" :size="14" /> Sign in
				</RouterLink>
			</div>
		</div>
	</div>
</template>
