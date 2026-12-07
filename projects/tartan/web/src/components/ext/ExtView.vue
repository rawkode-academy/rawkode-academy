<script setup lang="ts">
/**
 * One contribution, rendered: posts `…/render/{render}` with what the view shows, renders the
 * document, and keeps it current. It renders again when an action invalidates the
 * contribution (here or in another view), when a filter changes its props, and, for a
 * document that declares `refreshOn` or shows a board (a view others change), every few
 * seconds while the page is visible: the web has no event stream yet. A document that declares
 * `refreshOn` says so with a quiet "Live" state (when it was last updated, a pause and a
 * refresh) at its top right.
 */
import { computed, onBeforeUnmount, onMounted, reactive, ref, shallowRef, watch } from "vue";
import { useRouter } from "vue-router";
import { css } from "styled-system/css";
import { button } from "styled-system/recipes";
import { ApiError, isNotFound } from "../../lib/api.ts";
import { client, registry } from "../../lib/client.ts";
import { basePath, type Contribution, entityPath, mayRun, resolveHref, type ViewContext } from "../../lib/contributions.ts";
import { settings } from "../../lib/settings.ts";
import type { UiDocument, UiNode } from "../../lib/tartan-ui.ts";
import { onInvalidate, runAction } from "../../lib/ui-actions.ts";
import type { UiContext } from "../../lib/ui-context.ts";
import Icon from "../ui/Icon.vue";
import MissingNotice from "../ui/MissingNotice.vue";
import ProblemAlert from "../ui/ProblemAlert.vue";
import Skeleton from "../ui/Skeleton.vue";
import UiRenderer from "./UiRenderer.vue";
import { repoLocation } from "../../lib/paths.ts";

const props = defineProps<{
	org: string;
	repo: string;
	contribution: Contribution;
	view?: ViewContext;
	/** How a page that is missing says so; panels and widgets show an error instead. */
	page?: boolean;
	/** The props of the first render (a page shown in a dialog gets `{dialog: true}`). */
	initialProps?: Record<string, unknown>;
}>();
const emit = defineEmits<{ doc: [doc: UiDocument | undefined] }>();
const router = useRouter();

const doc = shallowRef<UiDocument>();
const error = shallowRef<unknown>();
const renderProps = ref<Record<string, unknown>>({ ...props.initialProps });
const holds = ref(0);
const updatedAt = ref<number | null>(null);
let controller: AbortController | undefined;

const all = computed(() => registry.get(props.org, props.repo));
const view = computed<ViewContext>(() => props.view ?? {});

const load = async ({ quiet = false } = {}) => {
	controller?.abort();
	const current = new AbortController();
	controller = current;
	if (!quiet) error.value = undefined;
	try {
		const next = await client.render(
			props.org,
			props.repo,
			props.contribution.extension,
			props.contribution.render,
			{ ...view.value, props: renderProps.value },
			current.signal,
		);
		if (controller !== current) return;
		doc.value = next;
		updatedAt.value = Date.now();
		error.value = undefined;
	} catch (cause) {
		if (controller !== current || (cause instanceof DOMException && cause.name === "AbortError")) return;
		if (!quiet || !doc.value) error.value = cause;
	}
};

watch(
	() => [props.org, props.repo, props.contribution.extension, props.contribution.render, JSON.stringify(view.value), settings.sandbox],
	() => {
		renderProps.value = { ...props.initialProps };
		doc.value = undefined;
		void load();
	},
	{ immediate: true },
);
watch(doc, (value) => emit("doc", value));

const stop = onInvalidate((extension, ids) => {
	const c = props.contribution;
	if (extension !== c.extension) return;
	if (ids.includes(c.id) || ids.includes(c.render) || (c.page && ids.includes(c.page.id))) void load({ quiet: true });
});

// One object for the document's whole life, its getters reading the current state.
const context: UiContext = {
	get org() {
		return props.org;
	},
	get repo() {
		return props.repo;
	},
	get extension() {
		return props.contribution.extension;
	},
	get contribution() {
		return props.contribution;
	},
	get base() {
		return basePath(all.value, props.org, props.repo, props.contribution.extension);
	},
	get view() {
		return view.value;
	},
	get props() {
		return renderProps.value;
	},
	may: (action) => mayRun(all.value, props.contribution.extension, action),
	run: async (action, payload, options) => {
		try {
			const result = await runAction(
				(extension, id, body) => client.act(props.org, props.repo, extension, id, body),
				props.contribution.extension,
				action,
				{ ...view.value, payload, contribution: props.contribution.render },
				{ router, replace: (next) => (doc.value = next), base: context.base, follow: options?.follow },
			);
			// Badges may have changed.
			void registry.refresh(props.org, props.repo);
			return result;
		} catch (cause) {
			if (cause instanceof ApiError && cause.status === 409) void load({ quiet: true });
			throw cause;
		}
	},
	rerender: (next) => {
		renderProps.value = { ...renderProps.value, ...next };
		void load({ quiet: true });
	},
	tool: (name, args, signal) =>
		client.tool(props.org, props.repo, props.contribution.extension, name, args, signal, "read"),
	link: (href) => resolveHref(href, basePath(all.value, props.org, props.repo, props.contribution.extension)),
	entityLink: (kind, id) => entityPath(all.value, props.org, props.repo, kind, id),
	hold: () => {
		holds.value += 1;
		let released = false;
		return () => {
			if (!released) holds.value -= 1;
			released = true;
		};
	},
};

// Polling, for documents that show what others change.
const hasBoard = (node: UiNode): boolean =>
	node.t === "board" || ("children" in node && Array.isArray(node.children) && node.children.some(hasBoard));
/** The document says it follows events: it shows its live state. */
const declaresLive = computed(() => (doc.value?.refreshOn?.length ?? 0) > 0);
const paused = ref(false);
const live = computed(() => !!doc.value && !paused.value && (declaresLive.value || hasBoard(doc.value.root)));
let timer: ReturnType<typeof setInterval> | undefined;
let clock: ReturnType<typeof setInterval> | undefined;
const now = ref(Date.now());
const updatedText = computed(() => {
	if (updatedAt.value === null) return "";
	const seconds = Math.max(0, Math.round((now.value - updatedAt.value) / 1000));
	return seconds < 2 ? "Updated just now" : seconds < 60 ? `Updated ${seconds}s ago` : `Updated ${Math.round(seconds / 60)}m ago`;
});
watch(
	declaresLive,
	(shown) => {
		clearInterval(clock);
		if (shown) clock = setInterval(() => (now.value = Date.now()), 1000);
	},
	{ immediate: true },
);
const schedule = () => {
	clearInterval(timer);
	if (!live.value) return;
	timer = setInterval(() => {
		if (document.visibilityState === "visible" && holds.value === 0) void load({ quiet: true });
	}, Math.max(1, settings.pollSeconds) * 1000);
};
watch([live, () => settings.pollSeconds], schedule);
onMounted(schedule);
onBeforeUnmount(() => {
	clearInterval(timer);
	clearInterval(clock);
	controller?.abort();
	stop();
});

defineExpose({ reload: () => load({ quiet: true }), state: reactive({ doc, error }) });

const styles = {
	// The live state sits at the top right, beside the document's first row (a board switcher,
	// say), which leaves it room; on narrow screens it comes first instead.
	view: css({
		position: "relative",
		"&[data-live=true] > div:last-child > * > :first-child": { pe: { md: "64" } },
	}),
	live: css({
		display: "flex",
		alignItems: "center",
		justifyContent: "flex-end",
		gap: "2",
		h: "7",
		mb: { base: "2", md: "0" },
		fontSize: "sm",
		color: "fg.muted",
		position: { base: "static", md: "absolute" },
		top: 0,
		right: 0,
		zIndex: 1,
	}),
	toggle: css({
		display: "inline-flex",
		alignItems: "center",
		gap: "1.5",
		px: "1.5",
		h: "6",
		borderRadius: "sm",
		color: "fg.muted",
		cursor: "pointer",
		_hover: { color: "fg.default", bg: "bg.subtle" },
		focusRing: "outside",
	}),
	dot: css({
		w: "2",
		h: "2",
		borderRadius: "full",
		bg: "fg.subtle",
		"&[data-live=true]": { bg: "success.solid", boxShadow: "0 0 0 3px token(colors.success.subtle)" },
	}),
	updated: css({ fontVariantNumeric: "tabular-nums", whiteSpace: "nowrap" }),
};
</script>

<template>
	<MissingNotice
		v-if="props.page && isNotFound(error)"
		:what="`${props.org}/${props.repo}/${props.view?.route ?? ''}`"
		:back="repoLocation(props.org, props.repo)"
		:back-label="`Back to ${props.repo}`"
	/>
	<ProblemAlert v-else-if="error" :error="error" :compact="!props.page" @retry="load()" />
	<Skeleton v-else-if="!doc" :rows="props.page ? 4 : 2" />
	<div
		v-else
		:class="styles.view"
		:data-contribution="`${props.contribution.extension}/${props.contribution.id}`"
		:data-live="declaresLive"
	>
		<div v-if="declaresLive" :class="styles.live">
			<button
				type="button"
				:class="styles.toggle"
				:aria-pressed="!paused"
				:title="paused ? 'Paused: click to follow changes again' : 'Following changes: click to pause'"
				@click="paused = !paused"
			>
				<span :class="styles.dot" :data-live="!paused" aria-hidden="true" />
				{{ paused ? "Paused" : "Live" }}
			</button>
			<span :class="styles.updated" aria-live="off">{{ updatedText }}</span>
			<button type="button" :class="button({ size: 'sm', variant: 'ghost' })" aria-label="Refresh" title="Refresh" @click="load({ quiet: true })">
				<Icon name="refresh" :size="14" />
			</button>
		</div>
		<div>
			<UiRenderer :doc="doc" :ctx="context" />
		</div>
	</div>
</template>
